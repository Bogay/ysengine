//! The schema plugin (crates/gay-schema) called from YS, as a game calls
//! it: a schema written as YAML data in the program, problems back as data.
#![cfg(feature = "schema")]

use gay_ys_host::Instance;

#[test]
fn a_game_checks_and_fills_data() {
    let mut i = Instance::new();
    let src = r#"!ys-0
schema =::
  type: map
  keys:
    name: {type: string, max: 8}
    color: {type: string, enum: [red, green, blue], optional: true, default: red}
    tags: {type: list, items: string, optional: true}

=>: vector(schema-check(schema {"name" "Bo"})
           schema-check(schema {"name" "Bartholomew" "color" "pink" "tags" ["a" 2]})
           schema-fill(schema {"name" "Bo"})
           empty?(schema-check("int" 3)))
"#;
    let out = i.eval(src).unwrap_or_else(|e| panic!("{e}"));
    let v = out.as_array().unwrap();
    assert_eq!(v[0], serde_json::json!([]));
    let mut msgs: Vec<String> = v[1].as_array().unwrap().iter().map(|p| format!("{} {}", p["path"], p["message"].as_str().unwrap())).collect();
    msgs.sort();
    assert_eq!(msgs, vec![
        "[\"color\"] is one of \"red\", \"green\", \"blue\", not \"pink\"",
        "[\"name\"] wants at most 8 characters, not 11 characters",
        "[\"tags\",1] wants a string, not 2",
    ]);
    assert_eq!(v[2], serde_json::json!({"name": "Bo", "color": "red"}));
    assert_eq!(v[3], serde_json::json!(true));
}

#[test]
fn a_wrong_schema_throws_and_says_where() {
    let mut i = Instance::new();
    let e = i.eval("!ys-0\n=>: schema-check({\"type\" \"map\" \"keys\" {\"a\" \"text\"}} {})\n").unwrap_err().to_string();
    assert!(e.contains("schema-check: the schema: keys.a: type is one of"), "{e}");
}
