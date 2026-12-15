//! The `perf` rules (crates/gay-ys-host/src/rules.rs): code that works but is
//! slow, mostly in the browser (docs/performance.md has the numbers). Like
//! the traps (traps.rs) they are found in the Clojure the front end makes,
//! and the `engine` group's `unknown-config-key` reads a literal config map
//! there too.

use crate::traps::Trap;
use std::collections::HashMap;
use std::rc::Rc;
use gay_ys::value::Value;

/// Lazy sequences: `nth` on one walks it from the start.
const LAZY: &[&str] = &["map", "filter", "remove", "keep", "mapcat", "concat", "take", "drop", "distinct", "for", "interleave", "partition"];

/// Calls that give a vector, where `peek` is the last item in one step.
const VECTORS: &[&str] = &["vec", "mapv", "filterv", "vector", "subvec", "conj", "into", "assoc"];

fn head(v: &Value) -> Option<&str> {
    match v {
        Value::List(l) => l.as_slice().first().and_then(Value::as_sym),
        _ => None,
    }
}

struct Finder<'a> {
    at: &'a HashMap<usize, usize>,
    out: Vec<Trap>,
    /// The top-level `defn` the walk is in.
    defn: String,
}

impl Finder<'_> {
    fn push(&mut self, off: usize, rule: &'static str, msg: String) {
        if !self.out.iter().any(|t| t.off == off && t.rule == rule) {
            self.out.push(Trap { off, rule, msg, ops: None });
        }
    }

    fn off(&self, v: &Value, or: usize) -> usize {
        match v {
            Value::List(l) => self.at.get(&(Rc::as_ptr(&l.items) as usize)).copied().unwrap_or(or),
            _ => or,
        }
    }

    fn walk(&mut self, v: &Value, off: usize) {
        match v {
            Value::Sym(s) if s.starts_with("Math/") => {
                let instead = match math_for(&s[5..]) {
                    Some(to) => format!("write `{to}`"),
                    None => "ysc has no direct replacement; write it with `clojure::math/` and core functions".to_string(),
                };
                self.push(
                    off,
                    "math-interop",
                    format!("`{s}` is host interop, which ysc doesn't run (\"host interop is not supported\"); {instead}"),
                );
            }
            Value::List(l) => {
                let off = self.off(v, off);
                self.list(l.as_slice(), off);
            }
            Value::Vec(xs) => xs.iter().for_each(|x| self.walk(x, off)),
            Value::Map(m) => {
                let pairs: Vec<(&Value, &Value)> = m.iter().collect();
                self.source_map(&pairs, off);
                m.iter().for_each(|(k, x)| {
                    self.walk(k, off);
                    self.walk(x, off);
                })
            }
            Value::Set(s) => s.iter().for_each(|x| self.walk(x, off)),
            _ => {}
        }
    }

    fn list(&mut self, items: &[Value], off: usize) {
        let h = items.first().and_then(Value::as_sym).unwrap_or("");
        match h {
            // Shaders are WGSL, not run: Math/ is fine there.
            "quote" | "comment" | "defshader" | "defshader-fn" | "defshader-vertex" => return,
            "nth" if items.get(1).and_then(head).is_some_and(|x| LAZY.contains(&x.trim_start_matches('+'))) => {
                let of = head(&items[1]).unwrap_or("");
                self.push(
                    off,
                    "nth-on-seq",
                    format!("`nth` on `{of}(...)` walks the lazy sequence from its start each time; make it a vector once (`mapv`, `filterv`, `vec`) and index that"),
                );
            }
            "last" | "+last" if items.get(1).and_then(head).is_some_and(|x| VECTORS.contains(&x)) => {
                let of = head(&items[1]).unwrap_or("");
                self.push(off, "last-on-vector", format!("`last` walks all of `{of}(...)`, a vector; `peek` gives its last item in one step"));
            }
            "reduce" if items.get(1).is_some_and(concat_on_acc) => {
                self.push(
                    off,
                    "concat-in-reduce",
                    "`concat` onto the accumulator in `reduce` builds a lazy sequence nested once per item, slow and deep enough to overflow the stack; \
                     use `into(acc ...)` or `conj`, or `mapcat` instead of the reduce"
                        .to_string(),
                );
            }
            "source-call" | "source-open" => {
                if let (Some(Value::Str(p)), Some(Value::Str(op))) = (items.get(1), items.get(2))
                    && let Some(msg) = source_op_problem(crate::plugins::source_ops(p), p, op, h == "source-open")
                {
                    self.push(off, "unknown-source-op", msg);
                }
            }
            "%" | "hash-map" => {
                let pairs: Vec<(&Value, &Value)> = items[1..].chunks(2).filter(|c| c.len() == 2).map(|c| (&c[0], &c[1])).collect();
                self.source_map(&pairs, off);
            }
            _ => {}
        }
        if self.defn == "update"
            && let Some((ns, f)) = h.split_once('/')
            && (ns == "json" || ns.ends_with(".json"))
        {
            self.push(
                off,
                "json-in-update",
                format!("`json/{f}` in `update` reads or writes JSON every tick; do it once (at load, or when the data changes) and keep the result in the state"),
            );
        }
        for x in items {
            self.walk(x, off);
        }
    }
}

impl Finder<'_> {
    /// A literal `source` effect, `{"source" "sysstat" "call" "sample"}`.
    fn source_map(&mut self, pairs: &[(&Value, &Value)], off: usize) {
        let get = |key: &str| pairs.iter().find(|(k, _)| matches!(k, Value::Str(s) | Value::Kw(s) if &**s == key)).and_then(|(_, v)| match v {
            Value::Str(s) => Some(s.to_string()),
            _ => None,
        });
        let Some(p) = get("source") else { return };
        let (op, stream) = match (get("call"), get("open")) {
            (Some(op), None) => (op, false),
            (None, Some(op)) => (op, true),
            _ => return,
        };
        if let Some(msg) = source_op_problem(crate::plugins::source_ops(&p), &p, &op, stream) {
            self.push(off, "unknown-source-op", msg);
        }
    }
}

/// What is wrong with asking plugin's source (whose ops are `ops`; None:
/// not a native plugin of this build, which isn't checked) for op, as a
/// stream or a call.
fn source_op_problem(ops: Option<&[crate::plugins::source::SourceOp]>, plugin: &str, op: &str, stream: bool) -> Option<String> {
    use crate::plugins::source::SourceOpKind;
    let ops = ops?;
    if ops.is_empty() {
        return Some(format!("the native plugin {plugin} has no source"));
    }
    let Some(o) = ops.iter().find(|o| o.name == op) else {
        let names: Vec<&str> = ops.iter().map(|o| o.name).collect();
        return Some(format!("{plugin}'s source has no operation {op:?} (it has {})", names.join(", ")));
    };
    match (o.kind, stream) {
        (SourceOpKind::Stream, false) => Some(format!("{plugin}'s {op} is a stream: open it with `source-open` (`open:`), not `source-call`")),
        (SourceOpKind::Call, true) => Some(format!("{plugin}'s {op} is a call: ask it with `source-call` (`call:`), not `source-open`")),
        _ => None,
    }
}

/// What to write for `Math/<f>`: `clojure::math/<f>` (camelCase as
/// kebab-case) when ysc has it, else the core function (`Math/max` is
/// `max`), else nothing.
fn math_for(f: &str) -> Option<String> {
    let kebab = if f.chars().all(|c| c.is_ascii_uppercase() || c == '_') {
        f.to_string()
    } else {
        let mut k = String::new();
        for c in f.chars() {
            if c.is_ascii_uppercase() {
                k.push('-');
            }
            k.push(c.to_ascii_lowercase());
        }
        k
    };
    if crate::code::is_core(&format!("clojure.math/{kebab}")) {
        Some(format!("clojure::math/{kebab}"))
    } else if crate::code::is_core(&kebab) {
        Some(kebab)
    } else {
        None
    }
}

/// `(fn [acc x] (concat acc ...))` or `\(concat(_1 ...))`.
fn concat_on_acc(f: &Value) -> bool {
    let Value::List(l) = f else { return false };
    let items = l.as_slice();
    if !matches!(items.first().and_then(Value::as_sym), Some("fn" | "fn*")) {
        return false;
    }
    let Some(Value::Vec(ps)) = items.iter().find(|x| matches!(x, Value::Vec(_))) else { return false };
    let first = match ps.iter().next() {
        Some(Value::Sym(s)) if &**s == "&" => match ps.iter().nth(1) {
            Some(Value::Vec(xs)) => xs.iter().next().and_then(Value::as_sym).map(str::to_string),
            _ => None,
        },
        Some(Value::Sym(s)) => Some(s.to_string()),
        _ => None,
    };
    let Some(acc) = first else { return false };
    fn has(v: &Value, acc: &str) -> bool {
        match v {
            Value::List(l) => {
                let xs = l.as_slice();
                (xs.first().and_then(Value::as_sym) == Some("concat") && xs.get(1).and_then(Value::as_sym) == Some(acc)) || xs.iter().any(|x| has(x, acc))
            }
            Value::Vec(xs) => xs.iter().any(|x| has(x, acc)),
            _ => false,
        }
    }
    items.iter().any(|x| has(x, &acc))
}

/// The perf problems in clj.
pub fn find(clj: &str) -> Vec<Trap> {
    let Ok((forms, lists)) = gay_ys::reader::read_all_with_offsets(clj) else { return Vec::new() };
    let at: HashMap<usize, usize> = lists.into_iter().collect();
    let mut f = Finder { at: &at, out: Vec::new(), defn: String::new() };
    for form in &forms {
        f.defn = top_defn(form).unwrap_or_default();
        f.walk(form, 0);
    }
    f.out
}

/// The name a top-level form defines with `defn`, inside `(+++ ...)` too.
fn top_defn(v: &Value) -> Option<String> {
    let Value::List(l) = v else { return None };
    let xs = l.as_slice();
    match xs.first().and_then(Value::as_sym)? {
        "defn" | "defn-" => xs.get(1).and_then(Value::as_sym).map(str::to_string),
        "+++" | "do" => xs.iter().skip(1).find_map(top_defn),
        _ => None,
    }
}

/// The keys of a `defn config()` that returns a literal map, with the
/// offset of the map: `(defn config [] (% "title" "Pong" ...))`.
pub fn config_keys(clj: &str) -> Vec<(String, usize)> {
    let Ok((forms, lists)) = gay_ys::reader::read_all_with_offsets(clj) else { return Vec::new() };
    let at: HashMap<usize, usize> = lists.into_iter().collect();
    fn find(v: &Value) -> Option<&[Value]> {
        let Value::List(l) = v else { return None };
        let xs = l.as_slice();
        match xs.first().and_then(Value::as_sym)? {
            "defn" if xs.get(1).and_then(Value::as_sym) == Some("config") => Some(xs),
            "+++" | "do" => xs.iter().skip(1).find_map(find),
            _ => None,
        }
    }
    let Some(defn) = forms.iter().find_map(find) else { return Vec::new() };
    let Some(body @ Value::List(l)) = defn.last() else { return Vec::new() };
    if head(body) != Some("%") {
        return Vec::new();
    }
    let off = at.get(&(Rc::as_ptr(&l.items) as usize)).copied().unwrap_or(0);
    l.as_slice()[1..].iter().step_by(2).filter_map(|k| match k {
        Value::Str(s) => Some((s.to_string(), off)),
        _ => None,
    }).collect()
}

/// The text values of a literal config map's keys, as [`config_keys`]
/// finds the map: `id: bogay.dev/farm` gives ("id", "bogay.dev/farm").
pub fn config_texts(clj: &str) -> Vec<(String, String)> {
    let Ok((forms, _)) = gay_ys::reader::read_all_with_offsets(clj) else { return Vec::new() };
    fn find(v: &Value) -> Option<&[Value]> {
        let Value::List(l) = v else { return None };
        let xs = l.as_slice();
        match xs.first().and_then(Value::as_sym)? {
            "defn" if xs.get(1).and_then(Value::as_sym) == Some("config") => Some(xs),
            "+++" | "do" => xs.iter().skip(1).find_map(find),
            _ => None,
        }
    }
    let Some(defn) = forms.iter().find_map(find) else { return Vec::new() };
    let Some(body @ Value::List(l)) = defn.last() else { return Vec::new() };
    if head(body) != Some("%") {
        return Vec::new();
    }
    l.as_slice()[1..].chunks(2).filter_map(|kv| match kv {
        [Value::Str(k), Value::Str(v)] => Some((k.to_string(), v.to_string())),
        _ => None,
    }).collect()
}

/// A key name close to name among known (an edit or two apart, or the
/// same but for case and `-_`), for "did you mean".
pub fn near<'a>(name: &str, known: &'a [String]) -> Option<&'a str> {
    let plain = |s: &str| s.to_lowercase().replace(['-', '_', ' '], "");
    let p = plain(name);
    let most = if name.chars().count() <= 4 { 1 } else { 2 };
    known
        .iter()
        .map(|k| (if plain(k) == p { 0 } else { edits(&p, &plain(k)) }, k.as_str()))
        .filter(|(d, _)| *d <= most)
        .min_by_key(|(d, _)| *d)
        .map(|(_, k)| k)
}

fn edits(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut prev = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let cur = row[j + 1];
            row[j + 1] = (prev + usize::from(ca != cb)).min(row[j] + 1).min(cur + 1);
            prev = cur;
        }
    }
    row[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clj(ys: &str) -> String {
        gay_ys_front::compile(&format!("!ys-0\n{ys}\n")).unwrap()
    }

    fn rules(ys: &str) -> Vec<&'static str> {
        find(&clj(ys)).into_iter().map(|t| t.rule).collect()
    }

    #[test]
    fn each_perf_rule() {
        assert_eq!(rules("x =: Math/sin(1)"), ["math-interop"]);
        assert_eq!(rules("x =: Math/PI"), ["math-interop"]);
        assert!(find(&clj("x =: Math/sin(1)"))[0].msg.contains("clojure::math/sin"));
        assert!(find(&clj("x =: Math/PI"))[0].msg.contains("clojure::math/PI"));
        // Only names ysc has: core max for Math/max, none for ulp.
        assert!(find(&clj("x =: Math/max(1 2)"))[0].msg.contains("write `max`"));
        assert!(find(&clj("x =: Math/abs(-1)"))[0].msg.contains("write `clojure::math/abs`"));
        assert!(find(&clj("x =: Math/toRadians(1)"))[0].msg.contains("write `clojure::math/to-radians`"));
        assert!(find(&clj("x =: Math/ulp(1.0)"))[0].msg.contains("no direct replacement"));
        assert_eq!(rules("x =: nth(map(inc xs) 3)"), ["nth-on-seq"]);
        assert_eq!(rules("x =: last(mapv(inc xs))"), ["last-on-vector"]);
        assert_eq!(rules("x =: reduce(fn([acc x] concat(acc [x])) [] xs)"), ["concat-in-reduce"]);
        assert_eq!(rules("x =: reduce(\\(concat(_1 f(_2))) [] xs)"), ["concat-in-reduce"]);
        assert_eq!(rules("defn update(s in): json/load(s.text)"), ["json-in-update"]);
    }

    #[test]
    fn source_ops_are_checked_against_the_plugin() {
        use crate::plugins::source::{SourceOp, SourceOpKind};
        static OPS: &[SourceOp] = &[
            SourceOp { name: "sample", kind: SourceOpKind::Call, args: "", doc: "" },
            SourceOp { name: "watch", kind: SourceOpKind::Stream, args: "", doc: "" },
        ];
        let p = |op: &str, stream: bool| source_op_problem(Some(OPS), "sys", op, stream);
        assert_eq!(p("sample", false), None);
        assert_eq!(p("watch", true), None);
        assert!(p("smaple", false).unwrap().contains("no operation \"smaple\" (it has sample, watch)"));
        assert!(p("watch", false).unwrap().contains("is a stream"));
        assert!(p("sample", true).unwrap().contains("is a call"));
        assert!(source_op_problem(Some(&[]), "spatial", "x", false).unwrap().contains("has no source"));
        assert_eq!(source_op_problem(None, "gitstat", "x", false), None);
        // Calls and literal maps are found; a plugin this build doesn't have is not checked.
        assert_eq!(rules("x =: source-call(\"spatial\" \"x\" \"a\")"), ["unknown-source-op"]);
        assert_eq!(rules("x =: hash-map(\"source\" \"spatial\" \"open\" \"x\")"), ["unknown-source-op"]);
        assert_eq!(rules("x =:: {source: spatial, call: x}"), ["unknown-source-op"]);
        assert!(rules("x =: source-call(\"gitstat\" \"status\" \"a\")").is_empty());
    }

    #[test]
    fn the_fast_spellings_pass() {
        for ok in [
            "x =: clojure::math/sin(1)",
            "x =: nth(mapv(inc xs) 3)",
            "x =: last(map(inc xs))",
            "x =: peek(mapv(inc xs))",
            "x =: reduce(fn([acc x] into(acc [x])) [] xs)",
            "x =: concat(a b)",
            "defn init(env): json/load(env.text)",
        ] {
            assert_eq!(rules(ok), Vec::<&str>::new(), "{ok}");
        }
        // Shaders are WGSL.
        assert_eq!(rules("defshader glow(uv color):\n  Math/sin(uv.x)"), Vec::<&str>::new());
    }

    #[test]
    fn reads_a_literal_config() {
        let ks = config_keys(&clj("defn config()::\n  title: Pong\n  widht: 640"));
        assert_eq!(ks.iter().map(|k| k.0.as_str()).collect::<Vec<_>>(), ["title", "widht"]);
        assert!(config_keys(&clj("defn config(): merge(base {\"title\" \"x\"})")).is_empty());
        let known = ["title".to_string(), "width".to_string(), "pixel-art".to_string()];
        assert_eq!(near("widht", &known), Some("width"));
        assert_eq!(near("pixel_art", &known), Some("pixel-art"));
        assert_eq!(near("volume", &known), None);
    }
}
