//! The plugin's lint rules (gay-plugin `NativeRule`): `gay-engine lint`,
//! the LSP and the editor run them with the built-in ones.

use gay_plugin::{LintCtx, LintHit, NativeRule, lint_map};
use gay_ys::value::Value;

pub static RULES: &[NativeRule] = &[NativeRule {
    id: "unknown-option",
    group: "correctness",
    pattern: "",
    summary: "an options map written in the code has a key the table function doesn't take",
    explain: "`table-query`, `table-csv`, `table-group`, `table-hist` and `table-xy` stop with an error at an option they don't know, such as `wher` for `where`. The lint checks options maps written in the call and names the keys the function takes.",
    check: unknown_option,
}];

fn unknown_option(v: &Value, _: &LintCtx) -> Option<LintHit> {
    let Value::List(l) = v else { return None };
    let xs = l.as_slice();
    let head = xs.first()?.as_sym()?;
    let (f, at, known) = crate::OPTIONS.iter().find(|(n, ..)| *n == head)?;
    let m = lint_map(xs.get(at + 1)?)?;
    for (k, _) in &m {
        let name = match k {
            Value::Str(s) | Value::Kw(s) => s.to_string(),
            _ => continue,
        };
        if !known.contains(&name.as_str()) {
            let msg = format!(
                "{f}: unknown option {name:?} (it takes {})",
                known.join(", ")
            );
            return Some(LintHit {
                message: msg,
                near: Some((name, 0)),
            });
        }
    }
    None
}
