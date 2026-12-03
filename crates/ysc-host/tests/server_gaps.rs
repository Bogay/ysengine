//! What a YS server needs from ysc that games didn't: Unicode-aware regexes
//! (`(?i)`, `\p{..}`) and `json/load` / `json/dump` by those names.

fn eval(src: &str) -> serde_json::Value {
    let mut i = ysc_host::Instance::new();
    i.eval(&format!("!ys-0\n{src}"))
        .unwrap_or_else(|e| panic!("{src}: {e}"))
}

#[test]
fn case_insensitive_regex() {
    assert_eq!(
        eval("re-find(/(?i)^bearer\\s+(\\S+)$/ 'BEARER abc')"),
        serde_json::json!(["BEARER abc", "abc"])
    );
    assert_eq!(
        eval("re-find(/(?i)straße/ 'STRASSE')"),
        serde_json::Value::Null
    );
    assert_eq!(eval("re-find(/(?i)é/ 'É')"), serde_json::json!("É"));
}

#[test]
fn unicode_classes() {
    assert_eq!(
        eval("re-find(/\\p{Cc}/ \"a\\tb\")"),
        serde_json::json!("\t")
    );
    assert_eq!(
        eval("re-seq(/\\p{Lu}/ 'aÄbC')"),
        serde_json::json!(["Ä", "C"])
    );
}

/// Script classes and Go's spellings of `\p`, each expected value checked
/// on libys.
#[test]
fn script_classes_match_libys() {
    use serde_json::json;
    let cases = [
        ("re-seq(/\\p{Greek}+/ 'abc αβγ ΔΕ x')", json!(["αβγ", "ΔΕ"])),
        ("re-find(/\\p{Han}+/ '漢字かな')", json!("漢字")),
        ("re-find(/\\p{Common}+/ '123 !')", json!("123 !")),
        (
            "re-find(/\\p{Inherited}/ str(char(0x300)))",
            json!("\u{300}"),
        ),
        // Script, not Script_Extensions: U+0345 is Inherited, not Greek.
        ("re-find(/\\p{Greek}/ str(char(0x345)))", json!(null)),
        ("re-find(/\\p{^Greek}+/ 'αβabc')", json!("abc")),
        ("re-find(/\\P{^Greek}/ 'aβ')", json!("β")),
        ("re-find(/[^\\P{Greek}]/ 'aβ')", json!("β")),
        ("re-find(/[\\p{Greek}\\d]+/ '1αβ2')", json!("1αβ2")),
        ("re-find(/\\PL+/ 'ab12c')", json!("12")),
        ("re-find(/[\\P{L}]+/ 'ab12')", json!("12")),
        ("re-find(/\\pN/ 'x٣')", json!("٣")),
        ("re-find(/\\p{Any}/ 'α')", json!("α")),
        ("re-find(/\\pC/ 'a\tb')", json!("\t")),
        // Go's C leaves out unassigned code points.
        (
            "count(re-seq(/\\p{C}/ str(char(0x378) char(0xE000) char(0xAD))))",
            json!(2),
        ),
        ("count(re-seq(/[\\P{C}]/ str(char(0x378) 'a')))", json!(2)),
        ("re-find(/(?i)\\p{Greek}/ 'Ω')", json!("Ω")),
        ("re-find(/(?i)\\P{Greek}/ 'Ω')", json!(null)),
        ("re-find(/(?i)\\P{Lu}/ 'A')", json!(null)),
        ("re-find(/(?i)[^\\p{Lu}]/ 'A')", json!(null)),
        // A string holds no surrogates: Cs matches nothing, and its negation anything.
        ("re-find(/\\p{Cs}|[\\p{Cs}x]/ 'ax')", json!("x")),
        ("re-find(/\\P{Cs}/ 'α')", json!("α")),
        ("re-find(/[^\\p{Cs}]/ 'α')", json!("α")),
        ("re-find(/[\\P{Cs}]/ 'α')", json!("α")),
        (
            "count(re-seq(/\\PC/ str(char(0x378) 'a' char(0xAD))))",
            json!(2),
        ),
    ];
    for (src, want) in cases {
        assert_eq!(eval(src), want, "{src}");
    }
}

/// Names libys refuses are errors on ysc too (Rust's `regex` alone would
/// take most of them), with a hint for a wrong case.
#[test]
fn unknown_unicode_classes_are_errors() {
    for src in [
        "\\p{greek}",
        "\\p{Grek}",
        "\\p{sc=Greek}",
        "\\p{Alphabetic}",
        "\\p{LC}",
        "\\p{Cn}",
        "\\p{Unknown}",
        "\\p{ Greek}",
        "\\p{Greek",
        "\\p",
        "\\pG",
    ] {
        let mut i = ysc_host::Instance::new();
        let e = i
            .eval(&format!("!ys-0\nre-find(/{src}/ 'a')"))
            .expect_err(src)
            .to_string();
        assert!(e.contains("bad regex"), "{src}: {e}");
    }
    let mut i = ysc_host::Instance::new();
    let e = i
        .eval("!ys-0\nre-find(/\\p{greek}/ 'a')")
        .unwrap_err()
        .to_string();
    assert!(e.contains("did you mean \\p{Greek}"), "{e}");
}

#[test]
fn json_by_its_short_name() {
    assert_eq!(
        eval("json/load('{\"a\":[1,2]}')"),
        serde_json::json!({"a": [1, 2]})
    );
    assert_eq!(eval("json/dump([1 'x'])"), serde_json::json!("[1,\"x\"]"));
}

/// Where Go's RE2 (libys) and Rust's `regex` read the same text differently,
/// ysc matches what libys matches (each expected value checked on libys).
#[test]
fn re2_meanings() {
    use serde_json::json;
    let cases = [
        (
            "re-seq(/\\w+/ 'héllo wörld')",
            json!(["h", "llo", "w", "rld"]),
        ),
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
