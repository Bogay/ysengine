//! Checking data against a schema written as data, a native plugin (#537).
//!
//! ```yaml
//! schema =::
//!   type: map
//!   keys:
//!     name: {type: string, max: 32}
//!     color: {type: string, enum: [red, green, blue], optional: true, default: red}
//!
//! problems =: schema-check(schema value)  # [] when it fits, else [{"path" ["name"] "message" "is missing"} ...]
//! value =: schema-fill(schema value)      # with the defaults of missing keys put in
//! ```
//!
//! For anything a game or app reads but didn't write: data files a player
//! brings, saves from an older version, `fs` and `http` answers, values
//! from other players. The problems come back as data, not an error, so the
//! code decides what to do; only a schema that is itself wrong throws. The
//! format is in [`check`]; gay-server checks actor messages with the same
//! code (app.yaml `actors.<kind>.messages`).

pub mod check;

use gay_plugin::{NativeFunction, NativePlugin};
use gay_ys::eval::{R, err};
use gay_ys::value::{Value, from_json, to_json};

pub use check::{Problem, Shape};

/// The plugin, as `gay_ys_host::plugins` lists it.
pub struct Schema;

static FUNCTIONS: &[NativeFunction] = &[
    NativeFunction {
        name: "schema-check",
        args: "schema value",
        min_args: 2,
        doc: "The ways value doesn't fit schema, as [{\"path\" [..] \"message\" ..} ...]; [] when it fits. A wrong schema throws.",
        f: schema_check,
    },
    NativeFunction {
        name: "schema-fill",
        args: "schema value",
        min_args: 2,
        doc: "value with the defaults of its maps' missing (or nil) keys put in, as schema gives them.",
        f: schema_fill,
    },
];

impl NativePlugin for Schema {
    fn name(&self) -> &'static str {
        "schema"
    }

    fn description(&self) -> &'static str {
        "Checks data against a schema written as data and gives the problems back as data (schema-check, schema-fill)."
    }

    fn version(&self) -> Option<&'static str> {
        Some(env!("CARGO_PKG_VERSION"))
    }

    fn license(&self) -> Option<&'static str> {
        Some(env!("CARGO_PKG_LICENSE"))
    }

    fn functions(&self) -> &'static [NativeFunction] {
        FUNCTIONS
    }
}

fn shape(v: &Value, f: &str) -> R<Shape> {
    match Shape::read(&to_json(v)) {
        Ok(s) => Ok(s),
        Err(e) => err(format!("{f}: the schema: {e}")),
    }
}

fn schema_check(a: &[Value]) -> R<Value> {
    let s = shape(&a[0], "schema-check")?;
    let problems: Vec<serde_json::Value> = s.check(&to_json(&a[1])).iter().map(Problem::to_json).collect();
    Ok(from_json(&serde_json::Value::Array(problems)))
}

fn schema_fill(a: &[Value]) -> R<Value> {
    let s = shape(&a[0], "schema-fill")?;
    Ok(from_json(&s.fill(&to_json(&a[1]))))
}
