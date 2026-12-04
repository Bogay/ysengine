//! The VM's state as plain data (plan §5.3): what a save, a replay or an
//! engine that keeps the story's state itself (one call per step) holds
//! between calls.
//!
//! Positions are op ids, never pcs, and variables go by name, so a state
//! taken on one build of a story resumes on an edited one:
//!
//! - an op id that is gone falls back to the start of the scene the state
//!   was in (in debug VMs, that scene's `requires` must hold); if that
//!   scene is gone too, to the start of the scene that fired the innermost
//!   event (leaving the event); then to the start of the story (outside
//!   every event), with a warning;
//! - a variable the story no longer declares is dropped, one whose value no
//!   longer fits its type takes its default, both with a warning; a new one
//!   takes its default.
//!
//! Ids of ops with no text of their own (`W`/`I`/`D`/`E`) count identical
//! ops in their scene, so deleting or inserting one of two identical ops
//! (two `#await-input("roll")` in one scene, say) can move a state taken
//! at the later one to the other without a warning.
//!
//! `engine-js/vm.js` writes and reads the same JSON.

use crate::expr::Value;
use serde_json::Value as Json;
use crate::ir::{Ir, Op};
use crate::vm::{Ret, Vm, MAX_EVENT_DEPTH};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct State {
    pub script_id: String,
    /// The build the state was taken on; resuming on another one may fall
    /// back (see the module docs).
    pub content_hash: String,
    /// The op the VM stopped at; `None` before the first `step`.
    pub at: Option<String>,
    /// The scene `at` is in: where to fall back to if `at` is gone.
    pub scene: Option<String>,
    /// Plain JSON, so a value that is no longer a valid one (e.g. from a
    /// hand-edited save) is a warning, not a failed load.
    pub vars: BTreeMap<String, Json>,
    /// The events being run, outermost first.
    pub stack: Vec<Frame>,
}

/// A running event: the `dispatch` that fired it, and whether its `back`
/// returns just after that dispatch (`after`) or to the dispatch itself (a
/// forced `then_choose` event).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Frame {
    pub at: String,
    pub after: bool,
    pub scene: Option<String>,
}

fn scene_name(ir: &Ir, pc: usize) -> Option<String> {
    ir.scene_of(pc).map(|si| ir.scenes[si].name.clone())
}

fn no_id(ir: &Ir, pc: usize) -> String {
    let op = &ir.ops[pc];
    match op {
        Op::Say { .. } | Op::Narrate { .. } | Op::Choice { .. } | Op::Stage { wait: true, .. } | Op::Input { .. } | Op::Dispatch { .. } | Op::End { .. } => {
            format!("op {pc} ({}) has no op id: link the story again with this avgc (IR {})", op.name(), crate::ir::IR_VERSION)
        }
        _ => format!("snapshot() at op {pc} ({}), which is not a suspension point", op.name()),
    }
}

impl<'a> Vm<'a> {
    /// The state as plain data. Call it before the first `step` or right
    /// after one (while the VM is suspended): those are the points a
    /// position can be named.
    pub fn snapshot(&self) -> Result<State, String> {
        let at = match self.ir.ops[self.pc].op_id() {
            Some(id) => Some(id.to_string()),
            None if self.pc == 0 => None,
            None => return Err(no_id(self.ir, self.pc)),
        };
        let stack = self
            .stack
            .iter()
            .map(|ret| match &self.ir.ops[ret.dispatch] {
                Op::Dispatch { op_id, .. } if !op_id.is_empty() => Ok(Frame { at: op_id.clone(), after: ret.after, scene: scene_name(self.ir, ret.dispatch) }),
                _ => Err(no_id(self.ir, ret.dispatch)),
            })
            .collect::<Result<Vec<_>, String>>()?;
        Ok(State {
            script_id: self.ir.script_id.clone(),
            content_hash: self.ir.content_hash.clone(),
            at,
            scene: scene_name(self.ir, self.pc),
            vars: self.ix.names.iter().cloned().zip(self.vars.iter().map(|v| serde_json::to_value(v).expect("values serialize"))).collect(),
            stack,
        })
    }

    /// A VM at `state`, plus warnings for anything that did not carry over
    /// (see the module docs). Call `step` next: it suspends again where
    /// the state was taken (the same line, menu, wait, input or dispatch),
    /// and the VM answers `advance`, `choose`, `provide` and `go` as the
    /// original did.
    pub fn resume(ir: &'a Ir, state: &State, debug: bool) -> Result<(Vm<'a>, Vec<String>), String> {
        if state.script_id != ir.script_id {
            return Err(format!("state is for script `{}`, not `{}`", state.script_id, ir.script_id));
        }
        if state.stack.len() > MAX_EVENT_DEPTH {
            return Err(format!("state has events nested deeper than {MAX_EVENT_DEPTH}"));
        }
        let mut vm = Vm::new(ir, debug)?;
        let mut warnings = Vec::new();
        for (name, json) in &state.vars {
            // 1.0 is the int 1, as in JSON.parse.
            let v = serde_json::from_value::<Value>(json.clone())
                .ok()
                .or_else(|| json.as_f64().filter(|f| f.fract() == 0.0 && f.abs() <= 9007199254740991.0).map(|f| Value::Int(f as i64)));
            match (vm.ix.pos.get(name), v) {
                (None, _) => warnings.push(format!("variable `{name}` is no longer declared; dropped")),
                (Some(&i), Some(v)) if vm.ix.types[i].admits(&v) => vm.vars[i] = v,
                // A value prints as JS prints it (9.0 as 9); anything else as JSON.
                (Some(&i), v) => {
                    let shown = v.map_or_else(|| json.to_string(), |v| v.to_string());
                    warnings.push(format!("`{name}` = {shown} no longer fits its type; it takes its default {}", vm.vars[i]))
                }
            }
        }
        let find = |id: &str, ok: fn(&Op) -> bool| ir.op_ids.get(id).copied().filter(|&pc| ok(&ir.ops[pc]));
        let mut stack = Vec::new();
        let mut fallback = None;
        for f in &state.stack {
            match find(&f.at, |op| matches!(op, Op::Dispatch { .. })) {
                Some(pc) => stack.push(Ret { dispatch: pc, after: f.after }),
                None => {
                    // The event's way back is gone: go back to where it was
                    // fired from, outside it and every event it fired.
                    fallback = Some((&f.scene, format!("dispatch {} is gone", f.at)));
                    break;
                }
            }
        }
        vm.stack = stack;
        if fallback.is_none() {
            match &state.at {
                None => vm.pc = 0,
                Some(id) => match find(id, |op| op.op_id().is_some()) {
                    Some(pc) => vm.pc = pc,
                    None => fallback = Some((&state.scene, format!("op {id} is gone"))),
                },
            }
        }
        if let Some((scene, what)) = fallback {
            // The scene named, or if it is gone too, the scene of the
            // innermost event's dispatch (leaving that event), then the
            // start of the story.
            let named = scene.as_ref().and_then(|s| ir.scenes.iter().position(|x| &x.name == s));
            let target = named.or_else(|| vm.stack.pop().and_then(|r| ir.scene_of(r.dispatch)));
            match target {
                Some(si) => {
                    let s = &ir.scenes[si];
                    warnings.push(format!("{what}; resuming at the start of scene `{}`", s.name));
                    vm.pc = s.begin;
                    // Entering the scene again: its `requires` must hold.
                    vm.check_edge(None, s.begin, &vm.vars)?;
                }
                None => {
                    warnings.push(format!("{what}; resuming at the start of the story"));
                    vm.pc = 0;
                    vm.stack.clear();
                }
            }
        }
        if vm.pc == 0 {
            // `new` checked the start with the default values, not these.
            vm.check_edge(None, 0, &vm.vars)?;
        }
        Ok((vm, warnings))
    }
}
