//! What a YS server needs from ysc that games didn't: Unicode-aware regexes
//! (`(?i)`, `\p{..}`) and `json/load` / `json/dump` by those names.

fn eval(src: &str) -> serde_json::Value {
    let mut i = ysc_host::Instance::new();
    i.eval(&format!("!ys-0\n{src}")).unwrap_or_else(|e| panic!("{src}: {e}"))
}

#[test]
fn case_insensitive_regex() {
    assert_eq!(eval("re-find(/(?i)^bearer\\s+(\\S+)$/ 'BEARER abc')"), serde_json::json!(["BEARER abc", "abc"]));
    assert_eq!(eval("re-find(/(?i)straße/ 'STRASSE')"), serde_json::Value::Null);
    assert_eq!(eval("re-find(/(?i)é/ 'É')"), serde_json::json!("É"));
}

#[test]
fn unicode_classes() {
    assert_eq!(eval("re-find(/\\p{Cc}/ \"a\\tb\")"), serde_json::json!("\t"));
    assert_eq!(eval("re-seq(/\\p{Lu}/ 'aÄbC')"), serde_json::json!(["Ä", "C"]));
}

#[test]
fn json_by_its_short_name() {
    assert_eq!(eval("json/load('{\"a\":[1,2]}')"), serde_json::json!({"a": [1, 2]}));
    assert_eq!(eval("json/dump([1 'x'])"), serde_json::json!("[1,\"x\"]"));
}
