//! The creation plugin (crates/gay-creation) called from YS, as a game calls it.
#![cfg(feature = "creation")]

use gay_ys_host::Instance;
use serde_json::{Value, json};

const START: &str = r#"!ys-0
G =: "a.example/works"
WORK =:: {game: "a.example/works", kind: works, version: 2, type: txt, data: "0 1\n"}
TAKES =:: {games: ["a.example/works"], kinds: {works: 2}}
defn packed(more): creation/pack(merge(WORK more))
defn opened(more): creation/open(get(packed(more) "bytes") TAKES)
"#;

fn run(src: &str) -> Value {
    Instance::new().eval(&format!("{START}{src}\n")).unwrap_or_else(|e| panic!("{e}"))
}

fn fails(src: &str) -> String {
    Instance::new().eval(&format!("{START}{src}\n")).expect_err(src).to_string()
}

#[test]
fn a_game_packs_a_work_and_opens_it() {
    let got = run("=>: opened({\"title\" \"A \u{202E}mill\" \"author\" \"Ann\" \"license\" \"CC0-1.0\" \"about\" \"\"})");
    assert_eq!(got["ok"], true, "{got}");
    for (k, v) in [("title", json!("A mill")), ("author", json!("Ann")), ("license", json!("CC0-1.0")), ("version", json!(2)), ("type", json!("txt")), ("data", json!("0 1\n")), ("from", json!([])), ("about", Value::Null)] {
        assert_eq!(got.get(k).cloned().unwrap_or_default(), v, "{k}");
    }
    let made = run(r#"=>: packed({"title" "A mill"})"#);
    assert_eq!(made["content"], got["content"]);
    assert_ne!(made["file"], got["file"]);
}

#[test]
fn an_opened_work_can_be_packed_again_and_named_as_the_source() {
    let got = run(
        r#"a =: opened({"title" "first"})
b =: opened({"data" "2" "from" creation/from([a])})
c =: opened({"data" "3" "from" creation/from([b])})
=>: vector((creation/pack(a).file == a.file) map(fn([w] get(w "title")) c.from) (c.from.1.hash == a.content))"#,
    );
    assert_eq!(got, json!([true, [null, "first"], true]));
}

#[test]
fn what_the_game_does_not_take_is_told_by_a_code() {
    let code = |takes: &str, more: &str| run(&format!(r#"=>: get(creation/open(get(packed({more}) "bytes") {takes}) "code")"#));
    assert_eq!(code(r#"{"games" ["b.example/x"] "kinds" {}}"#, "{}"), "game");
    assert_eq!(code(r#"{"games" [G] "kinds" {"other" 1}}"#, "{}"), "kind");
    assert_eq!(code(r#"{"games" [G] "kinds" {"works" 1}}"#, "{}"), "newer");
    assert_eq!(run(r#"=>: get(creation/open("aGVsbG8=" TAKES) "code")"#), "damaged");
    assert_eq!(run(r#"=>: get(packed({"title" apply(str repeat(201 "a"))}) "code")"#), "text");
}

#[test]
fn a_games_own_mistake_stops_it() {
    for (more, says) in [
        (r#"{"game" "works"}"#, "package id"),
        (r#"{"kind" "My Works"}"#, "kind"),
        (r#"{"version" 0}"#, "version"),
        (r#"{"type" "csv"}"#, "type"),
        (r#"{"data" [1]}"#, "json/dump"),
        (r#"{"tilte" "x"}"#, "tilte"),
        (r#"{"from" [{"hash" "x"}]}"#, "hash"),
    ] {
        let e = fails(&format!("=>: packed({more})"));
        assert!(e.contains(says), "{more}: {e}");
    }
}
