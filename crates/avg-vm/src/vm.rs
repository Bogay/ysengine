//! Concrete semantics and the headless VM (plan §5).
//!
//! `successors` is the single definition of what one op does to concrete
//! state. The VM uses it to run, and the verifier's counterexample search uses
//! it to enumerate paths, so the two cannot drift apart.

use crate::expr::{Expr, Value, VarType};
use crate::ir::{Ir, Op, TermRef};
use std::collections::HashMap;

pub type Vars = Vec<Value>;

pub struct Index {
    pub names: Vec<String>,
    pub types: Vec<VarType>,
    /// Per variable: what the engine may write at an `input` (externals).
    pub writes: Vec<Vec<Value>>,
    pub pos: HashMap<String, usize>,
}

impl Index {
    pub fn new(ir: &Ir) -> Index {
        let names = ir.var_names();
        let types: Vec<VarType> = names.iter().map(|n| ir.vars[n].ty.clone()).collect();
        let writes = names
            .iter()
            .zip(&types)
            // Only externals are written by the engine; they are bool or enum
            // (the linker enforces it), so their domains are small.
            .map(|(n, t)| match &ir.vars[n] {
                d if !d.external => Vec::new(),
                d => d.writes.clone().unwrap_or_else(|| domain(t)),
            })
            .collect();
        let pos = names.iter().enumerate().map(|(i, n)| (n.clone(), i)).collect();
        Index { names, types, writes, pos }
    }
    pub fn init(&self, ir: &Ir) -> Vars {
        self.names.iter().map(|n| ir.vars[n].init.clone()).collect()
    }
    pub fn eval(&self, e: &Expr, vars: &Vars) -> Result<Value, String> {
        e.eval(&|n: &str| self.pos.get(n).map(|&i| vars[i].clone()))
    }
    pub fn holds(&self, e: &Expr, vars: &Vars) -> Result<bool, String> {
        match self.eval(e, vars)? {
            Value::Bool(b) => Ok(b),
            v => Err(format!("condition `{e}` evaluated to {v}, not a bool")),
        }
    }
    /// Evaluate a stage command's `with` expressions.
    pub fn eval_with(&self, args: &serde_json::Value, vars: &Vars) -> Result<std::collections::BTreeMap<String, Value>, String> {
        crate::ir::stage_with(args)?.into_iter().map(|(k, e)| Ok((k, self.eval(&e, vars)?))).collect()
    }

    /// "a = 1, b = false" for the variables an expression mentions.
    pub fn describe(&self, e: &Expr, vars: &Vars) -> String {
        let mut names = Vec::new();
        e.vars(&mut names);
        names.sort();
        names.dedup();
        names
            .iter()
            .filter_map(|n| self.pos.get(n).map(|&i| format!("{n} = {}", vars[i])))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// The nondeterministic decision taken on an edge.
#[derive(Clone, Debug)]
pub enum Taken {
    /// The player picked a visible option (by its plain text).
    Choice(String),
    /// The engine wrote an external at an `input` op.
    Input(String, Value),
    /// The engine fired an event at a `dispatch` (`auto`: by itself).
    Fire { name: String, auto: bool },
    /// The engine fired nothing at a `dispatch` with `idle`.
    Idle,
}

impl Taken {
    pub fn describe(&self) -> String {
        match self {
            Taken::Choice(t) => format!("choose {t:?}"),
            Taken::Input(v, x) => format!("engine sets {v} = {x}"),
            Taken::Fire { name, auto: false } => format!("go to event {name:?}"),
            Taken::Fire { name, auto: true } => format!("event {name:?} fires"),
            Taken::Idle => "idle".into(),
        }
    }
    /// The scenario-file input that replays this decision (auto events need
    /// none: they are not a decision).
    pub fn as_input(&self) -> Option<serde_json::Value> {
        Some(match self {
            Taken::Choice(t) => serde_json::Value::String(t.clone()),
            Taken::Input(v, x) => serde_json::json!({ v: x }),
            Taken::Fire { name, auto: false } => serde_json::json!({ "go": name }),
            Taken::Fire { auto: true, .. } => return None,
            Taken::Idle => serde_json::json!({ "go": "idle" }),
        })
    }
}

/// Every value a bool, enum or (small) int variable can take.
pub fn domain(t: &VarType) -> Vec<Value> {
    match t {
        VarType::Bool => vec![Value::Bool(false), Value::Bool(true)],
        VarType::Enum { values } => values.iter().map(|v| Value::Str(v.clone())).collect(),
        VarType::Int { min, max } => (*min..=*max).map(Value::Int).collect(),
    }
}

/// Return addresses of the events being run (one per nested `dispatch`).
/// A running event's way back: the `dispatch` that fired it, and whether
/// `back` returns just after it (`after`) or to it (a forced `then_choose`
/// event).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Ret {
    pub dispatch: usize,
    pub after: bool,
}

impl Ret {
    /// The pc `back` returns to.
    pub fn to(self) -> usize {
        self.dispatch + usize::from(self.after)
    }
}

pub type Stack = Vec<Ret>;

/// Deepest allowed nesting of events dispatching further events.
pub const MAX_EVENT_DEPTH: usize = 16;

#[derive(Clone, Debug)]
pub struct Succ {
    pub to: usize,
    pub vars: Vars,
    pub stack: Stack,
    pub taken: Option<Taken>,
}

/// All concrete successors of `pc` in state (`vars`, `stack`). Deterministic
/// ops return one successor; `choice` one per visible option; `input` one per
/// value the engine may write; `dispatch` one per event the player may go to
/// (or just the auto event that fires); `end` none. An `assume` that does not
/// hold returns none (the path is infeasible).
pub fn successors(ir: &Ir, ix: &Index, pc: usize, vars: &Vars, stack: &Stack) -> Result<Vec<Succ>, String> {
    let at = |to: usize, vars: Vars, taken: Option<Taken>| Succ { to, vars, stack: stack.clone(), taken };
    let next = |vars: Vars| -> Result<Vec<Succ>, String> {
        if pc + 1 >= ir.ops.len() {
            return Err("fell off the end of the script".into());
        }
        Ok(vec![at(pc + 1, vars, None)])
    };
    let holds = |c: &Option<crate::expr::Expr>| -> Result<bool, String> {
        match c {
            Some(c) => ix.holds(c, vars),
            None => Ok(true),
        }
    };
    match &ir.ops[pc] {
        Op::End { .. } => Ok(vec![]),
        Op::Set { var, expr } => {
            let val = ix.eval(expr, vars)?;
            let i = ix.pos[var];
            if !ix.types[i].admits(&val) {
                return Err(format!("set `{var}` = {val} is outside its declared type"));
            }
            let mut v = vars.clone();
            v[i] = val;
            next(v)
        }
        Op::Jump { target, when } => {
            if holds(when)? {
                Ok(vec![at(ir.target(target), vars.clone(), None)])
            } else {
                next(vars.clone())
            }
        }
        Op::Branch { cond, then, otherwise } => {
            let t = if ix.holds(cond, vars)? { then } else { otherwise };
            Ok(vec![at(ir.target(t), vars.clone(), None)])
        }
        Op::Choice { options, .. } => {
            let mut out = Vec::new();
            for o in options {
                if holds(&o.when)? {
                    out.push(at(ir.target(&o.to), vars.clone(), Some(Taken::Choice(o.plain.clone()))));
                }
            }
            Ok(out)
        }
        Op::Input { var, .. } => {
            if pc + 1 >= ir.ops.len() {
                return Err("fell off the end of the script".into());
            }
            let i = ix.pos[var];
            Ok(ix.writes[i]
                .iter()
                .cloned()
                .map(|x| {
                    let mut v = vars.clone();
                    v[i] = x.clone();
                    at(pc + 1, v, Some(Taken::Input(var.clone(), x)))
                })
                .collect())
        }
        Op::Dispatch { hook, idle, .. } => {
            if pc + 1 >= ir.ops.len() {
                return Err("fell off the end of the script".into());
            }
            if stack.len() >= MAX_EVENT_DEPTH {
                return Err(format!("events nested deeper than {MAX_EVENT_DEPTH}"));
            }
            let mut available = Vec::new();
            for e in ir.events_of(hook) {
                if holds(&e.meta.when)? {
                    available.push(e);
                }
            }
            let fire = |e: &crate::ir::EventInfo| {
                let mut st = stack.clone();
                st.push(Ret { dispatch: pc, after: !e.meta.then_choose });
                Succ { to: e.entry, vars: vars.clone(), stack: st, taken: Some(Taken::Fire { name: e.name.clone(), auto: e.meta.auto }) }
            };
            // An available auto event fires by itself (the first: highest
            // priority, then script order); otherwise the player picks.
            if let Some(e) = available.iter().find(|e| e.meta.auto) {
                return Ok(vec![fire(e)]);
            }
            let mut out: Vec<Succ> = available.iter().map(|e| fire(e)).collect();
            if *idle {
                out.push(at(pc + 1, vars.clone(), Some(Taken::Idle)));
            }
            Ok(out)
        }
        Op::Back => {
            let mut st = stack.clone();
            let ret = st.pop().ok_or("`back` with no event to return from")?.to();
            Ok(vec![Succ { to: ret, vars: vars.clone(), stack: st, taken: None }])
        }
        Op::Finale => {
            for e in ir.endings_by_priority() {
                if holds(&e.meta.when)? {
                    return Ok(vec![at(e.entry, vars.clone(), None)]);
                }
            }
            Err("finale: no ending matches".into())
        }
        Op::Assume { expr } => {
            if ix.holds(expr, vars)? {
                next(vars.clone())
            } else {
                Ok(vec![])
            }
        }
        // No successor: a VM stops here with `unreachable_message`, and the
        // verifier reports any path that gets here (E250).
        Op::Unreachable => Ok(vec![]),
        Op::Declare { .. } | Op::External { .. } | Op::Character { .. } | Op::Animation { .. } | Op::Term { .. } | Op::Rule { .. } => {
            Err("declaration op in a linked program".into())
        }
        Op::Stage { args, .. } => {
            ix.eval_with(args, vars)?;
            next(vars.clone())
        }
        _ => next(vars.clone()),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ContractKind {
    Requires,
    Ensures,
}

impl ContractKind {
    pub fn word(self) -> &'static str {
        match self {
            ContractKind::Requires => "requires",
            ContractKind::Ensures => "ensures",
        }
    }
}

/// The contracts an edge `from -> to` must satisfy: `ensures` of the scene it
/// leaves, `requires` of the scene it enters. `from = None` is program start.
///
/// An edge enters scene T if it lands anywhere in T from outside T (including
/// a jump to an anchor in T's body), or lands on T's head from inside T. It
/// leaves scene S under the mirror-image rule.
pub fn edge_contracts(ir: &Ir, from: Option<usize>, to: usize) -> Vec<(ContractKind, usize, &Expr)> {
    let mut out = Vec::new();
    let to_scene = ir.scene_of(to);
    let from_scene = from.and_then(|f| ir.scene_of(f));
    if let Some(si) = from_scene {
        if to_scene != Some(si) || to == ir.scenes[si].begin {
            if let Op::SceneBegin { ensures: Some(e), .. } = &ir.ops[ir.scenes[si].begin] {
                out.push((ContractKind::Ensures, si, e));
            }
        }
    }
    if let Some(ti) = to_scene {
        if from_scene != Some(ti) || to == ir.scenes[ti].begin {
            if let Op::SceneBegin { requires: Some(e), .. } = &ir.ops[ir.scenes[ti].begin] {
                out.push((ContractKind::Requires, ti, e));
            }
        }
    }
    out
}

/// The contracts an `end` at `from` must satisfy: ending the story leaves
/// the scene the `end` is in, so that scene's `ensures` must hold.
pub fn end_contracts(ir: &Ir, from: usize) -> Vec<(ContractKind, usize, &Expr)> {
    match ir.scene_of(from) {
        Some(si) => match &ir.ops[ir.scenes[si].begin] {
            Op::SceneBegin { ensures: Some(e), .. } => vec![(ContractKind::Ensures, si, e)],
            _ => vec![],
        },
        None => vec![],
    }
}

/// Ops a VM may run between two suspensions (`Vm::step` calls). A run longer
/// than this is a runtime error in every VM.
pub const STEP_BUDGET: usize = 1_000_000;

/// Steps (suspensions) a headless runner (scenarios, traces, the simulator)
/// allows before giving up on a run: a story may loop through lines or
/// menus forever, which is not a VM error but would never end a test.
pub const RUN_STEP_LIMIT: usize = 100_000;

/// The error a headless runner reports past [`RUN_STEP_LIMIT`].
pub fn run_limit_error() -> String {
    format!("run did not finish within {RUN_STEP_LIMIT} steps (a loop of lines or menus?)")
}

/// The runtime error a VM raises when `step` exceeds [`STEP_BUDGET`].
pub const BUDGET_ERROR: &str = "step budget exhausted (infinite loop without suspension?)";

/// Whether `Vm::step` stops at op `pc` in state `vars` (shows a line, a
/// menu, waits, asks the engine, or halts) rather than running on. A
/// `dispatch` runs on when a forced (auto) event is available.
pub fn suspends(ir: &Ir, ix: &Index, pc: usize, vars: &Vars) -> Result<bool, String> {
    Ok(match &ir.ops[pc] {
        Op::Say { .. } | Op::Narrate { .. } | Op::Choice { .. } | Op::Input { .. } | Op::End { .. } => true,
        Op::Stage { wait, .. } => *wait,
        Op::Dispatch { hook, .. } => {
            for e in ir.events_of(hook) {
                if e.meta.auto && e.meta.when.as_ref().map_or(Ok(true), |w| ix.holds(w, vars))? {
                    return Ok(false);
                }
            }
            true
        }
        _ => false,
    })
}

// ---------------------------------------------------------------------------
// Obligations: conditions that must hold where an op does something
// ---------------------------------------------------------------------------
//
// An obligation is a condition that must hold at op `pc` whenever its guard
// does. The verifier proves every obligation on every path (and reports a
// replayable path when one can fail); debug VMs assert them. Nothing is
// assumed after an obligation, so every failing one is reported.
//
// Kinds: a term shown to the player must be known (generated by the linker
// from mentions), and a `#check` op states a condition directly (written by
// authors, or by a game's own Typst functions).

#[derive(Clone, Debug)]
pub enum ObKind<'a> {
    /// A term mention: `known` of `r.term` must hold.
    Term(&'a TermRef),
    /// A `#check` op: `expr` must hold. `rule` names it in messages.
    Check { rule: &'a str, expr: &'a Expr },
    /// A site of a declared rule: its condition for `subject` must hold.
    Rule { rule: &'a str, subject: &'a str },
}

#[derive(Clone, Debug)]
pub struct Obligation<'a> {
    pub kind: ObKind<'a>,
    /// The obligation applies only when this holds (None: always).
    pub guard: Option<&'a Expr>,
    /// `Some(hook)` for an event's title or place on a dispatch menu: it
    /// applies only when the menu is shown (no forced event fires instead).
    pub menu: Option<&'a str>,
    /// Where it applies, for messages: "the narration", "option \"...\"", ...
    pub site: String,
}

impl<'a> Obligation<'a> {
    /// The condition that must hold.
    pub fn cond(&self, ir: &'a Ir) -> &'a Expr {
        match self.kind {
            ObKind::Term(r) => &ir.terms[&r.term].known,
            ObKind::Check { expr, .. } => expr,
            ObKind::Rule { rule, subject } => &ir.rules[rule].subjects[subject],
        }
    }
    /// The rule it belongs to: `known` for terms, the check's rule otherwise.
    pub fn rule(&self) -> &'a str {
        match self.kind {
            ObKind::Term(_) => "known",
            ObKind::Check { rule, .. } | ObKind::Rule { rule, .. } => rule,
        }
    }
}

/// Every obligation of op `pc`, in a fixed order (the verifier keys
/// findings by position in this list). Shared by the VMs and the verifier.
pub fn obligations(ir: &Ir, pc: usize) -> Vec<Obligation<'_>> {
    let term = |r, guard, menu, site: String| Obligation { kind: ObKind::Term(r), guard, menu, site };
    let mut out = Vec::new();
    match &ir.ops[pc] {
        Op::Check { expr, rule } => out.push(Obligation {
            kind: ObKind::Check { rule: rule.as_deref().unwrap_or("check"), expr },
            guard: None,
            menu: None,
            site: format!("op {pc}"),
        }),
        Op::Say { speaker, terms, .. } => {
            for r in terms {
                let site = if r.how == "speaker" { "the speaker name".to_string() } else { format!("{speaker}'s line") };
                out.push(term(r, None, None, site));
            }
        }
        Op::Narrate { terms, .. } => out.extend(terms.iter().map(|r| term(r, None, None, "the narration".into()))),
        Op::Stage { kind, terms, .. } => out.extend(terms.iter().map(|r| term(r, None, None, format!("the `{kind}` texts")))),
        Op::Choice { options, .. } => {
            for o in options {
                for r in &o.terms {
                    out.push(term(r, o.when.as_ref(), None, format!("option {:?}", o.plain)));
                }
            }
        }
        Op::Dispatch { hook, terms, .. } => {
            for r in terms {
                out.push(term(r, None, Some(hook), format!("the title of dispatch `{hook}`")));
            }
            for e in ir.events_of(hook) {
                // A forced event is never on the menu: it just fires.
                if e.meta.auto {
                    continue;
                }
                for r in &e.meta.terms {
                    out.push(term(r, e.meta.when.as_ref(), Some(hook), format!("event `{}` on the `{hook}` menu", e.name)));
                }
            }
        }
        _ => {}
    }
    // Declared rules, as the linker placed them.
    for rs in ir.rule_sites.get(&pc).into_iter().flatten() {
        out.push(Obligation {
            kind: ObKind::Rule { rule: &rs.rule, subject: &rs.subject },
            guard: rs.guard.as_ref(),
            menu: rs.menu.as_deref(),
            site: rs.site.clone(),
        });
    }
    out
}

/// The obligations of op `pc` that apply in state `vars` and fail, as
/// (index into `obligations`, obligation). Errors are evaluation errors.
pub fn violations<'a>(ir: &'a Ir, ix: &Index, pc: usize, vars: &Vars) -> Result<Vec<(usize, Obligation<'a>)>, String> {
    let obs = obligations(ir, pc);
    if obs.is_empty() {
        return Ok(Vec::new());
    }
    // A dispatch shows no menu when a forced event is available.
    let menu_shown = |hook: &str| -> Result<bool, String> {
        for e in ir.events_of(hook) {
            if e.meta.auto && e.meta.when.as_ref().map_or(Ok(true), |w| ix.holds(w, vars))? {
                return Ok(false);
            }
        }
        Ok(true)
    };
    let mut out = Vec::new();
    for (k, o) in obs.into_iter().enumerate() {
        if let Some(hook) = o.menu {
            if !menu_shown(hook)? {
                continue;
            }
        }
        if let Some(g) = o.guard {
            if !ix.holds(g, vars)? {
                continue;
            }
        }
        if !ix.holds(o.cond(ir), vars)? {
            out.push((k, o));
        }
    }
    Ok(out)
}

/// The error message for a failing obligation (both VMs print it exactly).
pub fn violation_message(ir: &Ir, ix: &Index, o: &Obligation, vars: &Vars) -> String {
    let cond = o.cond(ir);
    match &o.kind {
        ObKind::Term(r) => {
            let how = match r.how.as_str() {
                "marked" => "marked with #t",
                "speaker" => "speaker name",
                _ => "found in the text; wrap it in #nt[...] if it is not this term",
            };
            format!(
                "term not yet known: 「{}」 (term `{}`, {how}) in {}, but `{cond}` is false: {}",
                r.text,
                r.term,
                o.site,
                ix.describe(cond, vars)
            )
        }
        ObKind::Check { rule, .. } => {
            format!("check failed: rule `{rule}` at {}: `{cond}` is false: {}", o.site, ix.describe(cond, vars))
        }
        ObKind::Rule { rule, subject } => {
            format!("check failed: rule `{rule}` for `{subject}` at {}: `{cond}` is false: {}", o.site, ix.describe(cond, vars))
        }
    }
}

/// The error of a VM that reaches `#unreachable()` (the same in both VMs).
pub fn unreachable_message(pc: usize) -> String {
    format!("reached #unreachable() at op {pc}")
}

// ---------------------------------------------------------------------------
// Headless VM
// ---------------------------------------------------------------------------

/// A `stage` command for the engine. The VM does not interpret it.
#[derive(Clone, Debug)]
pub struct StageCmd {
    pub kind: String,
    pub args: serde_json::Value,
    /// `args.with`, evaluated against the state when the command ran.
    pub with: std::collections::BTreeMap<String, Value>,
}

#[derive(Debug)]
pub enum Suspend {
    Line { speaker: Option<String>, line_id: String, plain: String },
    Choice { visible: Vec<String> },
    Wait { kind: String, args: serde_json::Value, with: std::collections::BTreeMap<String, Value> },
    Input { var: String },
    /// The engine chooses what happens next: one of `options` (events of
    /// `hook` that can fire now, in priority order) or, if `idle`, nothing.
    Dispatch { hook: String, title: Option<String>, options: Vec<DispatchOption>, idle: bool },
    Halt { ending: Option<String> },
}

#[derive(Clone, Debug)]
pub struct DispatchOption {
    pub name: String,
    pub at: Option<String>,
    pub title: Option<String>,
}

pub struct Vm<'a> {
    pub ir: &'a Ir,
    pub ix: Index,
    pub pc: usize,
    pub vars: Vars,
    /// Return addresses of the events being run.
    pub stack: Stack,
    /// Debug builds assert contracts on every edge (plan §4.1).
    pub debug: bool,
    pub log: Vec<String>,
    /// Non-waiting `stage` commands since the host last drained them, in
    /// order: the engine's command bus (backgrounds, music, effects).
    pub stages: Vec<StageCmd>,
    budget: usize,
}

impl<'a> Vm<'a> {
    pub fn new(ir: &'a Ir, debug: bool) -> Result<Vm<'a>, String> {
        let ix = Index::new(ir);
        let vars = ix.init(ir);
        let vm = Vm { ir, ix, pc: 0, vars, stack: Vec::new(), debug, log: Vec::new(), stages: Vec::new(), budget: STEP_BUDGET };
        vm.check_edge(None, 0, &vm.vars)?;
        Ok(vm)
    }

    pub fn get(&self, name: &str) -> Option<&Value> {
        self.ix.pos.get(name).map(|&i| &self.vars[i])
    }

    pub(crate) fn check_edge(&self, from: Option<usize>, to: usize, vars: &Vars) -> Result<(), String> {
        if !self.debug {
            return Ok(());
        }
        for (kind, si, e) in edge_contracts(self.ir, from, to) {
            if !self.ix.holds(e, vars)? {
                return Err(format!(
                    "contract violation: scene `{}` {} `{e}` failed with {}",
                    self.ir.scenes[si].name,
                    kind.word(),
                    self.ix.describe(e, vars)
                ));
            }
        }
        Ok(())
    }

    /// Debug builds assert the `ensures` of the scene an `end` leaves.
    fn check_end(&self) -> Result<(), String> {
        if !self.debug {
            return Ok(());
        }
        for (kind, si, e) in end_contracts(self.ir, self.pc) {
            if !self.ix.holds(e, &self.vars)? {
                return Err(format!(
                    "contract violation: scene `{}` {} `{e}` failed with {}",
                    self.ir.scenes[si].name,
                    kind.word(),
                    self.ix.describe(e, &self.vars)
                ));
            }
        }
        Ok(())
    }

    /// Debug builds assert the current op's obligations (terms, checks).
    fn check_obligations(&self) -> Result<(), String> {
        if !self.debug {
            return Ok(());
        }
        match violations(self.ir, &self.ix, self.pc, &self.vars)?.first() {
            Some((_, o)) => Err(violation_message(self.ir, &self.ix, o, &self.vars)),
            None => Ok(()),
        }
    }

    fn take(&mut self, s: Succ) -> Result<(), String> {
        self.check_edge(Some(self.pc), s.to, &s.vars)?;
        self.pc = s.to;
        self.vars = s.vars;
        self.stack = s.stack;
        Ok(())
    }

    fn succ(&self) -> Result<Vec<Succ>, String> {
        successors(self.ir, &self.ix, self.pc, &self.vars, &self.stack)
    }

    /// The text as the player sees it: like `plain` (the hashing form), but
    /// `var` nodes show the variable's current value (strings unquoted).
    pub fn render(&self, node: &serde_json::Value) -> String {
        fn go(vm: &Vm, n: &serde_json::Value, out: &mut String) {
            match n.get("t").and_then(|t| t.as_str()) {
                Some("text") => out.push_str(n["s"].as_str().unwrap_or("")),
                Some("var") => match vm.get(n["name"].as_str().unwrap_or("")) {
                    Some(Value::Str(s)) => out.push_str(s),
                    Some(v) => out.push_str(&v.to_string()),
                    None => {}
                },
                Some("br") => out.push('\n'),
                Some("pause") => {}
                _ => {
                    if let Some(cs) = n.get("c").and_then(|c| c.as_array()) {
                        cs.iter().for_each(|c| go(vm, c, out))
                    }
                }
            }
        }
        let mut s = String::new();
        go(self, node, &mut s);
        s
    }

    /// Run until the next suspension point, for at most [`STEP_BUDGET`] ops.
    pub fn step(&mut self) -> Result<Suspend, String> {
        self.budget = STEP_BUDGET;
        loop {
            if self.budget == 0 {
                return Err(BUDGET_ERROR.into());
            }
            self.budget -= 1;
            self.check_obligations()?;
            match &self.ir.ops[self.pc] {
                Op::Say { speaker, line_id, text, .. } => {
                    let plain = self.render(text);
                    return Ok(Suspend::Line { speaker: Some(speaker.clone()), line_id: line_id.clone(), plain });
                }
                Op::Narrate { line_id, text, .. } => {
                    let plain = self.render(text);
                    return Ok(Suspend::Line { speaker: None, line_id: line_id.clone(), plain });
                }
                Op::Dispatch { hook, idle, title, .. } => {
                    let mut succ = self.succ()?;
                    if succ.is_empty() {
                        return Err(format!("dispatch `{hook}` has nothing that can happen (soft lock)"));
                    }
                    // An auto event is not a decision: run it.
                    if let Some(Taken::Fire { auto: true, .. }) = &succ[0].taken {
                        let s = succ.remove(0);
                        self.take(s)?;
                        continue;
                    }
                    let options = succ
                        .iter()
                        .filter_map(|s| match &s.taken {
                            Some(Taken::Fire { name, .. }) => {
                                let e = self.ir.events.iter().find(|e| &e.name == name).expect("fired event exists");
                                Some(DispatchOption { name: name.clone(), at: e.meta.at.clone(), title: e.meta.title.clone() })
                            }
                            _ => None,
                        })
                        .collect();
                    return Ok(Suspend::Dispatch { hook: hook.clone(), title: title.clone(), options, idle: *idle });
                }
                Op::Choice { .. } => {
                    let succ = self.succ()?;
                    if succ.is_empty() {
                        return Err(format!("choice at op {} has no visible options (soft lock)", self.pc));
                    }
                    let visible = succ
                        .into_iter()
                        .map(|s| match s.taken {
                            Some(Taken::Choice(t)) => t,
                            _ => unreachable!("choice successors carry their option"),
                        })
                        .collect();
                    return Ok(Suspend::Choice { visible });
                }
                Op::Stage { kind, args, wait: true, .. } => {
                    let with = self.ix.eval_with(args, &self.vars)?;
                    return Ok(Suspend::Wait { kind: kind.clone(), args: args.clone(), with });
                }
                Op::Input { var, .. } => return Ok(Suspend::Input { var: var.clone() }),
                Op::End { ending, .. } => {
                    self.check_end()?;
                    return Ok(Suspend::Halt { ending: ending.clone() });
                }
                // Proven dead by the verifier; there is nothing to run on to.
                Op::Unreachable => return Err(unreachable_message(self.pc)),
                // Asserted in debug builds only (plan §4.4); release runs on.
                Op::Assume { expr } => {
                    if self.debug && !self.ix.holds(expr, &self.vars)? {
                        return Err(format!(
                            "assumption failed at op {}: `{expr}` with {}",
                            self.pc,
                            self.ix.describe(expr, &self.vars)
                        ));
                    }
                    if self.pc + 1 >= self.ir.ops.len() {
                        return Err("fell off the end of the script".into());
                    }
                    let s = Succ { to: self.pc + 1, vars: self.vars.clone(), stack: self.stack.clone(), taken: None };
                    self.take(s)?;
                }
                op => {
                    if let Op::Stage { kind, args, .. } = op {
                        self.log.push(format!("[stage] {kind} {args}"));
                        let with = self.ix.eval_with(args, &self.vars)?;
                        self.stages.push(StageCmd { kind: kind.clone(), args: args.clone(), with });
                    }
                    let s = self.succ()?.remove(0);
                    self.take(s)?;
                }
            }
        }
    }

    /// Resume a `Dispatch`: fire the named event, or `None` to idle.
    pub fn go(&mut self, event: Option<&str>) -> Result<(), String> {
        if !matches!(self.ir.ops[self.pc], Op::Dispatch { .. }) {
            return Err("go() while not at a dispatch".into());
        }
        let s = self
            .succ()?
            .into_iter()
            .find(|s| match (&s.taken, event) {
                (Some(Taken::Fire { name, .. }), Some(e)) => name == e,
                (Some(Taken::Idle), None) => true,
                _ => false,
            })
            .ok_or_else(|| match event {
                Some(e) => format!("event {} cannot happen now", serde_json::Value::from(e)),
                None => "cannot idle here".to_string(),
            })?;
        self.take(s)
    }

    /// Resume after a `Line` or `Wait`.
    pub fn advance(&mut self) -> Result<(), String> {
        match &self.ir.ops[self.pc] {
            Op::Say { .. } | Op::Narrate { .. } | Op::Stage { wait: true, .. } => {}
            op => return Err(format!("advance() while suspended at {}", op.name())),
        }
        let s = self.succ()?.remove(0);
        self.take(s)
    }

    /// Resume a `Choice` with an index into the visible options.
    pub fn choose(&mut self, visible: usize) -> Result<String, String> {
        if !matches!(self.ir.ops[self.pc], Op::Choice { .. }) {
            return Err("choose() while not at a choice".into());
        }
        let mut succ = self.succ()?;
        if visible >= succ.len() {
            let texts: Vec<String> = succ
                .iter()
                .filter_map(|s| match &s.taken {
                    Some(Taken::Choice(t)) => Some(t.clone()),
                    _ => None,
                })
                .collect();
            return Err(format!("option {visible} not visible; visible: {}", serde_json::Value::from(texts)));
        }
        let s = succ.remove(visible);
        let text = match &s.taken {
            Some(Taken::Choice(t)) => t.clone(),
            _ => unreachable!("choice successors carry their option"),
        };
        self.take(s)?;
        Ok(text)
    }

    /// Resume an `Input` with the value the engine wrote.
    pub fn provide(&mut self, value: Value) -> Result<(), String> {
        let Op::Input { var, .. } = &self.ir.ops[self.pc] else {
            return Err("provide() while not at an input".into());
        };
        let s = self.succ()?
            .into_iter()
            .find(|s| matches!(&s.taken, Some(Taken::Input(_, x)) if *x == value))
            .ok_or_else(|| format!("{value} is not a valid value for external `{var}`"))?;
        self.take(s)
    }
}
