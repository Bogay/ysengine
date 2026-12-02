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

/// Where Go's RE2 (libys) and Rust's `regex` read the same text differently,
/// ysc matches what libys matches (each expected value checked on libys).
#[test]
fn re2_meanings() {
    use serde_json::json;
    let cases = [
        ("re-seq(/\\w+/ 'héllo wörld')", json!(["h", "llo", "w", "rld"])),
        ("re-seq(/\\b\\w+\\b/ 'héllo')", json!(["h", "llo"])),
        ("re-seq(/\\d/ '١2')", json!(["2"])),
        ("re-seq(/\\s/ 'a\u{a0}b c')", json!([" "])),
        ("re-seq(/[\\w-]+/ 'a-é_b')", json!(["a-", "_b"])),
        ("re-seq(/[^\\d]/ 'a1b')", json!(["a", "b"])),
        ("re-seq(/[\\W]/ 'aé!')", json!(["é", "!"])),
        ("re-seq(/[[a]+/ 'x[a')", json!(["[a"])),
        ("re-seq(/[a&&b]/ 'a&b')", json!(["a", "&", "b"])),
        ("re-seq(/[[:alpha:]]+/ 'abé')", json!(["ab"])),
        ("re-seq(/[]a]/ ']a')", json!(["]", "a"])),
        ("re-seq(/\\bé/ 'aé é')", json!(["é"])),
        ("re-find(/(?i)\\w/ '\u{212a}')", json!("\u{212a}")),
        ("re-find(/(?i)[a-z]+/ 'ÀBC')", json!("BC")),
        ("words('a\u{a0}b c')", json!(["a\u{a0}b", "c"])),
        ("str(/\\w+/)", json!("\\w+")),
        ("re-seq(/\\Q[a]\\E\\w/ '[a]b')", json!(["[a]b"])),
    ];
    for (src, want) in cases {
        assert_eq!(eval(src), want, "{src}");
    }
}
