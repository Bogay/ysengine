//! The plugin's lint rules (gay-plugin `NativeRule`): `gay-engine lint`,
//! the LSP and the editor run them with the built-in ones.

use gay_plugin::{LintCtx, LintHit, NativeRule, lint_get, lint_map};
use gay_ys::value::Value;

pub static RULES: &[NativeRule] = &[NativeRule {
    id: "duplicate-id",
    group: "correctness",
    pattern: "",
    summary: "two nodes of one ui have the same id",
    explain: "A ui's ids name the nodes `tui-hit` and `tui-row` answer with, so each must be different: drawing a ui in which two nodes share an id stops with an error. The lint finds two nodes with the same id written in one literal ui (a rows or cols node's children, as written, not those a function call makes). Give one of them another id.",
    check: duplicate_id,
}];

/// The literal ids in node and the nodes written under it.
fn ids(v: &Value, out: &mut Vec<String>) {
    let Some(m) = lint_map(v) else { return };
    if let Some(Value::Str(id)) = lint_get(&m, "id") {
        out.push(id.to_string());
    }
    if let Some(Value::Vec(kids)) = lint_get(&m, "children") {
        for k in kids.iter() {
            ids(k, out);
        }
    }
}

/// A rows or cols node whose children (or itself) repeat an id: each pair
/// is found at the node that holds both, so it is said once.
fn duplicate_id(v: &Value, _: &LintCtx) -> Option<LintHit> {
    let m = lint_map(v)?;
    // Only a ui's rows and cols nodes have children (an editor tree's
    // nodes have them too, and aren't the plugin's).
    if lint_get(&m, "rows").is_none() && lint_get(&m, "cols").is_none() {
        return None;
    }
    let Some(Value::Vec(kids)) = lint_get(&m, "children") else {
        return None;
    };
    let mut seen: Vec<String> = Vec::new();
    if let Some(Value::Str(id)) = lint_get(&m, "id") {
        seen.push(id.to_string());
    }
    for k in kids.iter() {
        let mut here = Vec::new();
        ids(k, &mut here);
        for id in &here {
            if seen.contains(id) {
                let msg = format!(
                    "{id:?} is the id of another node in this ui too, so drawing it stops with an error"
                );
                return Some(LintHit {
                    message: msg,
                    near: Some((id.clone(), 1)),
                });
            }
        }
        seen.extend(here);
    }
    None
}
