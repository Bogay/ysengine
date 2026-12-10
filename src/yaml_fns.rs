//! `yaml/load` and `yaml/dump` for YS code (#478): YAML text to data and
//! back, with the engine's own parser (the fuzzed `load::Yaml`, as for
//! `data/*.yaml`) and writer (`yaml_out`, as for the `fs` effect's `yaml`),
//! so text a game makes reads back the same and matches what a save writes.
//! The desktop and the browser's module both install them in every runtime.

use gay_ys_host::gay_ys;
use gay_ys::eval::{R, err};
use gay_ys::value::Value;

/// Put `yaml/load` and `yaml/dump` into `ys`.
pub fn install(ys: &mut gay_ys_host::Instance) {
    ys.define_native("ys.v0.yaml/load", yaml_load, 1);
    ys.define_native("ys.v0.yaml/dump", yaml_dump, 1);
}

/// YAML text as data: map keys are strings, an empty text is nil. Bad YAML
/// is a catchable error that says where.
fn yaml_load(a: &[Value]) -> R<Value> {
    let Value::Str(text) = &a[0] else {
        return err("yaml/load takes a string");
    };
    match crate::load::load::<crate::load::Yaml>(text) {
        Ok(y) => Ok(gay_ys::value::from_json(&y.0)),
        Err(e) => err(format!("yaml/load: {e}")),
    }
}

/// Data as YAML text, ending in a newline, written as the `fs` effect
/// writes a `yaml` file.
fn yaml_dump(a: &[Value]) -> R<Value> {
    Ok(Value::str(&crate::yaml_out::to_yaml(&gay_ys::value::to_json(&a[0]))))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(src: &str) -> serde_json::Value {
        let mut ys = gay_ys_host::Instance::new();
        install(&mut ys);
        ys.eval(src).unwrap()
    }

    #[test]
    fn load_and_dump_round_trip() {
        // YS code can't hold ": " in a string, so the text is put together.
        let v = run("!ys-0\n=>: yaml/load(str(\"a:\" \" 1\\nb:\" \" [x, y]\\n2:\" \" two\\n\"))\n");
        assert_eq!(v, serde_json::json!({"a": 1, "b": ["x", "y"], "2": "two"}));
        let t = run("!ys-0\n=>: yaml/dump({\"name\" \"Bo\" \"hp\" 3 \"tags\" [\"a\" \"b\"]})\n");
        assert_eq!(t.as_str().unwrap(), crate::yaml_out::to_yaml(&serde_json::json!({"name": "Bo", "hp": 3, "tags": ["a", "b"]})));
        let back = run("!ys-0\n=>: yaml/load(yaml/dump({\"name\" \"Bo\" \"hp\" 3 \"tags\" [\"a\" \"b\"]}))\n");
        assert_eq!(back, serde_json::json!({"name": "Bo", "hp": 3, "tags": ["a", "b"]}));
        assert!(t.as_str().unwrap().ends_with('\n'));
    }

    #[test]
    fn bad_yaml_is_a_catchable_error() {
        let v = run("!ys-0\n=>: try(yaml/load(str(\"a:\" \" [\")) catch(Exception e ex-message(e)))\n");
        let msg = v.as_str().unwrap();
        assert!(msg.starts_with("yaml/load:"), "{msg}");
        let v = run("!ys-0\n=>: yaml/load(\"\")\n");
        assert_eq!(v, serde_json::Value::Null);
    }
}
