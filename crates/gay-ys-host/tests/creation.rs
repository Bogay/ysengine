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

/// A 2 x 1 picture as fs-open-picture gives one.
const DOTS: &str = "iVBORw0KGgoAAAANSUhEUgAAAAIAAAABCAIAAAB7QOjdAAAADUlEQVR4nGP4zwAE/wEHAAH/4iOeWQAAAABJRU5ErkJggg==";

#[test]
fn a_work_carries_pictures_to_a_game_that_takes_them() {
    let run = |src: &str| run(&format!("DOTS =: \"{DOTS}\"\nWITH =:: {{pictures: {{crest: {{bytes:: DOTS}}}}}}\n{src}"));
    let open = |kind: &str| run(&format!("=>: creation/open(get(packed(WITH) \"bytes\") {{\"games\" [G] \"kinds\" {{\"works\" {kind}}}}})"));
    let got = open(r#"{"version" 2 "pictures" 1 "side" 2}"#);
    assert_eq!((&got["ok"], &got["pictures"]), (&json!(true), &json!({"crest": {"bytes": DOTS, "size": [2, 1]}})), "{got}");
    assert_eq!(open(r#"{"version" 2 "pictures" 1}"#)["ok"], true);
    for kind in ["2", r#"{"version" 2}"#, r#"{"version" 2 "pictures" 1 "side" 1}"#] {
        assert_eq!(open(kind)["code"], "files", "{kind}");
    }
    assert_eq!(open(r#"{"version" 1 "pictures" 1}"#)["code"], "newer");
    // Opened and packed again it is the same work, and without its picture another.
    let same = run("TAKE =:: {games: [a.example/works], kinds: {works: {version: 2, pictures: 4}}}\nw =: creation/open(get(packed(WITH) \"bytes\") TAKE)\n=>: vector((creation/pack(w).file == w.file) (get(packed({}) \"content\") == w.content))");
    assert_eq!(same, json!([true, false]));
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
        (r#"{"pictures" ["AAAA"]}"#, "map"),
        (r#"{"pictures" {"My crest" {"bytes" "AAAA"}}}"#, "name"),
        (r#"{"pictures" {"crest" "AAAA"}}"#, "map"),
        (r#"{"pictures" {"crest" {"size" [1 1]}}}"#, "bytes"),
        (r#"{"pictures" {"crest" {"bytes" "AAAA"}}}"#, "fs-open-picture"),
    ] {
        let e = fails(&format!("=>: packed({more})"));
        assert!(e.contains(says), "{more}: {e}");
    }
    for (kinds, says) in [(r#"{"works" {"pictures" 1}}"#, "version"), (r#"{"works" {"version" 1 "pictures" 17}}"#, "1 to 16"), (r#"{"works" {"version" 1 "sounds" 1}}"#, "sounds"), (r#"{"works" "1"}"#, "version")] {
        let e = fails(&format!(r#"=>: creation/open("aGVsbG8=" {{"games" [G] "kinds" {kinds}}})"#));
        assert!(e.contains(says), "{kinds}: {e}");
    }
}
