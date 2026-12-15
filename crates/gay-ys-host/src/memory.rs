//! The state's census as the profile report's `memory` section shows it
//! (crates/gay/src/tools/memprof.rs on the desktop, web/memory.js in the browser): counts of
//! each kind of value and the largest parts, with their paths.

use serde_json::{json, Value as Json};
use gay_ys::census::Census;

/// `(state-values, largest)` of the report's `memory` section; each part's
/// `share` is of `whole` bytes (the state's size).
pub fn census_json(c: &Census, whole: usize) -> (Json, Json) {
    let k = &c.counts;
    let counts = json!({
        "total": k.total(), "maps": k.maps, "vectors": k.vectors, "lists": k.lists, "sets": k.sets,
        "strings": k.strings, "keywords": k.keywords, "numbers": k.numbers, "other": k.other,
    });
    let whole = whole.max(1) as f64;
    let largest: Vec<Json> = c
        .largest
        .iter()
        .map(|p| {
            let path: Vec<Json> = p.path.iter().map(gay_ys::value::to_json).collect();
            json!({
                "path": path, "at": at(&path), "bytes": p.bytes,
                "share": (p.bytes as f64 / whole * 1000.0).round() / 1000.0,
                "kind": p.kind, "items": p.items, "of": p.of,
            })
        })
        .collect();
    (counts, Json::Array(largest))
}

/// A path as people write it: `enemies[3].pos`.
pub fn at(path: &[Json]) -> String {
    let mut out = String::new();
    for k in path {
        match k {
            Json::Number(n) => out.push_str(&format!("[{n}]")),
            Json::String(s) if !s.is_empty() && !s.contains(['.', '[', ']', ' ']) => {
                if !out.is_empty() {
                    out.push('.');
                }
                out.push_str(s);
            }
            other => out.push_str(&format!("[{other}]")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_read_well() {
        assert_eq!(at(&[json!("enemies"), json!(3), json!("pos")]), "enemies[3].pos");
        assert_eq!(at(&[json!("a b"), json!("c")]), "[\"a b\"].c");
    }
}
