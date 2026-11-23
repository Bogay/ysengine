//! The Code tool's and the LSP's questions (lint, complete, def-of, refs)
//! about a game file of any text, with the engine's prelude.
#![no_main]
use libfuzzer_sys::fuzz_target;
use serde_json::json;
use std::sync::OnceLock;

fn prelude() -> &'static str {
    static P: OnceLock<String> = OnceLock::new();
    P.get_or_init(|| {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../src/prelude");
        let mut names: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
        names.retain(|p| p.extension().is_some_and(|x| x == "ys"));
        names.sort();
        names.iter().map(|p| std::fs::read_to_string(p).unwrap()).collect::<Vec<_>>().join("\n")
    })
}

fuzz_target!(|data: &[u8]| {
    // The first byte picks the line the questions are about.
    let Some((&at, rest)) = data.split_first() else { return };
    let Ok(src) = std::str::from_utf8(rest) else { return };
    let sources = vec![("main.ys".to_string(), src.to_string())];
    let line = at as u32 % (src.lines().count() as u32 + 2);
    let name = src.split(|c: char| c.is_whitespace() || "()[]{}:".contains(c)).find(|w| !w.is_empty()).unwrap_or("x");
    for req in [
        json!({"op": "lint", "only": ["main.ys"], "defs": true}),
        json!({"op": "complete", "prefix": &name[..name.len().min(3)], "file": "main.ys", "line": line}),
        json!({"op": "def-of", "name": name, "file": "main.ys", "line": line}),
        json!({"op": "refs", "name": name, "file": "main.ys", "line": line, "col": at as u32 % 40}),
    ] {
        let _ = ysc_host::code::request(&req, &sources, prelude());
    }
});
