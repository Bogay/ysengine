//! The plugin's lint rules (gay-plugin `NativeRule`): `gay-engine lint`,
//! the LSP and the editor run them with the built-in ones.

use gay_plugin::{LintCtx, LintHit, NativeRule, lint_map};
use gay_ys::value::Value;

pub static RULES: &[NativeRule] = &[NativeRule {
    id: "bad-script",
    group: "correctness",
    pattern: "yarn-compile($X)",
    summary: "a Yarn script written in the code doesn't compile",
    explain: "`yarn-compile` with a script in a string (or a map of file names to strings) in the code compiles it when the game runs, and stops there when it doesn't compile. The lint compiles it now and shows the Yarn error, with its line in the script.",
    check: bad_script,
}];

/// The files of a literal script: a string, or a map of names to strings.
fn files(v: &Value) -> Option<Vec<(String, String)>> {
    match v {
        Value::Str(s) => Some(vec![("main".to_string(), s.to_string())]),
        _ => lint_map(v)?
            .iter()
            .map(|(k, v)| match (k, v) {
                (Value::Str(k) | Value::Kw(k), Value::Str(t)) => {
                    Some((k.to_string(), t.to_string()))
                }
                _ => None,
            })
            .collect(),
    }
}

fn bad_script(_: &Value, ctx: &LintCtx) -> Option<LintHit> {
    let mut fs = files(ctx.binds.get("$X")?)?;
    fs.sort();
    let errors = crate::compile(&fs).err()?;
    Some(LintHit::new(format!(
        "this Yarn doesn't compile: {}",
        crate::report(&errors).replace('\n', "; ")
    )))
}
