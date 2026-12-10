//! What a value is made of, for the engine's memory profiler: how many
//! values of each kind it holds, and its largest parts (by the bytes they
//! retain, like [`Value::retained_bytes`]) with the path to each.
//!
//! The walk goes level by level, one `seen` set per level, so a part shared
//! by two places counts for the first one found at that level, and a parent
//! counts all of its children (a part is never smaller than its children).
//! Children of a part too small to make the list are not visited, the items
//! of a vector (and the entries of a big map) are stood for by the biggest
//! of them, and parts under 64 bytes are left out.

use crate::value::Value;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashSet};

/// How many values of each kind a value holds (itself included). Maps,
/// lists and sets held twice count once.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Counts {
    pub maps: usize,
    pub vectors: usize,
    pub lists: usize,
    pub sets: usize,
    pub strings: usize,
    /// Keywords and symbols.
    pub keywords: usize,
    /// Whole numbers and floats.
    pub numbers: usize,
    /// nil, booleans, functions, atoms, ...
    pub other: usize,
}

impl Counts {
    pub fn total(&self) -> usize {
        self.maps
            + self.vectors
            + self.lists
            + self.sets
            + self.strings
            + self.keywords
            + self.numbers
            + self.other
    }
}

/// One part of a value: where it is, what it retains, what it is.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    /// Map keys and vector/list indexes from the top (a set's items have
    /// no path of their own and are not listed).
    pub path: Vec<Value>,
    pub bytes: usize,
    /// "map", "vector", "list", "set", "string", "keyword", "atom", ...
    pub kind: &'static str,
    /// Entries of a map, items of a vector, list or set, bytes of a string.
    pub items: Option<usize>,
    /// Some(n): this is the biggest of the n items of a vector or list (or
    /// one of the biggest entries of a big map), listed in place of all of
    /// them.
    pub of: Option<usize>,
}

/// How many of a vector's (or list's) items, and of a big map's entries,
/// the list takes; a map is big past `BIG_MAP` entries.
const SIBLINGS_SEQ: usize = 1;
const SIBLINGS_MAP: usize = 3;
const BIG_MAP: usize = 32;

fn parent_kind(v: &Value) -> &'static str {
    match v {
        Value::Atom(a) => parent_kind(&a.borrow()),
        v => kind(v),
    }
}

/// What [`census`] found.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Census {
    /// Bytes the whole value retains.
    pub bytes: usize,
    pub counts: Counts,
    /// The largest parts below the top, largest first.
    pub largest: Vec<Part>,
}

/// Count `v`'s values and find its `top` largest parts, looking at most
/// `depth` levels down.
pub fn census(v: &Value, top: usize, depth: usize) -> Census {
    let mut counts = Counts::default();
    let mut seen = HashSet::new();
    count(v, &mut counts, &mut seen);
    let bytes = v.retained_bytes(&mut HashSet::new());

    // The best `top` parts so far, smallest on top. The sequence number
    // keeps the order stable among equal sizes (found first wins).
    let mut heap: BinaryHeap<Reverse<(usize, Reverse<usize>)>> = BinaryHeap::new();
    let mut parts: Vec<Part> = Vec::new();
    let mut frontier: Vec<(Vec<Value>, Value, usize)> = vec![(Vec::new(), v.clone(), bytes)];
    for _ in 0..depth {
        if frontier.is_empty() || top == 0 {
            break;
        }
        let mut seen = HashSet::new();
        let mut next = Vec::new();
        for (path, parent, _) in frontier {
            let mut kids: Vec<(Value, usize, Value)> = Vec::new();
            each_child(&parent, |key, child| {
                let b = child.retained_bytes(&mut seen);
                if b > 0 {
                    kids.push((key, b, child.clone()));
                }
            });
            // A vector's items, or the entries of a big map, are usually
            // many things of one kind (enemies, tiles): the biggest of them
            // stand for the rest instead of filling the list.
            let n = kids.len();
            let cap = match parent_kind(&parent) {
                "vector" | "list" => SIBLINGS_SEQ,
                _ if n > BIG_MAP => SIBLINGS_MAP,
                _ => n,
            };
            if cap < n {
                kids.sort_by_key(|k| Reverse(k.1));
                kids.truncate(cap);
            }
            let of = (cap < n || (cap == SIBLINGS_SEQ && n > 1)).then_some(n);
            for (key, b, child) in kids {
                let full = heap.len() >= top;
                let min = heap.peek().map_or(0, |Reverse((b, _))| *b);
                if b < 64 || (full && b <= min) {
                    continue;
                }
                let mut p = path.clone();
                p.push(key);
                let i = parts.len();
                parts.push(Part {
                    path: p.clone(),
                    bytes: b,
                    kind: kind(&child),
                    items: items(&child),
                    of,
                });
                heap.push(Reverse((b, Reverse(i))));
                if heap.len() > top {
                    heap.pop();
                }
                if has_children(&child) {
                    next.push((p, child, b));
                }
            }
        }
        // A child of a part that fell out of the list is smaller still.
        let min = if heap.len() >= top {
            heap.peek().map_or(0, |Reverse((b, _))| *b)
        } else {
            0
        };
        next.retain(|(_, _, b)| *b > min);
        frontier = next;
    }
    let mut keep: Vec<(usize, usize)> = heap
        .into_iter()
        .map(|Reverse((b, Reverse(n)))| (b, n))
        .collect();
    keep.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    let largest = keep.into_iter().map(|(_, n)| parts[n].clone()).collect();
    Census {
        bytes,
        counts,
        largest,
    }
}

fn kind(v: &Value) -> &'static str {
    match v {
        Value::Nil => "nil",
        Value::Bool(_) => "boolean",
        Value::Int(_) | Value::Float(_) => "number",
        Value::Str(_) => "string",
        Value::Kw(_) | Value::Sym(_) => "keyword",
        Value::List(_) => "list",
        Value::Vec(_) => "vector",
        Value::Map(_) => "map",
        Value::Set(_) => "set",
        Value::Atom(_) => "atom",
        Value::Fn(_) => "function",
        _ => "other",
    }
}

fn items(v: &Value) -> Option<usize> {
    match v {
        Value::Str(s) | Value::Kw(s) | Value::Sym(s) => Some(s.len()),
        Value::List(l) => Some(l.as_slice().len()),
        Value::Vec(x) => Some(x.len()),
        Value::Map(m) => Some(m.len()),
        Value::Set(s) => Some(s.len()),
        Value::Atom(a) => items(&a.borrow()),
        _ => None,
    }
}

fn has_children(v: &Value) -> bool {
    match v {
        Value::List(_) | Value::Vec(_) | Value::Map(_) => true,
        Value::Atom(a) => has_children(&a.borrow()),
        _ => false,
    }
}

/// Call `f(key, child)` for each map entry or vector/list item (an atom:
/// for what it holds).
fn each_child(v: &Value, mut f: impl FnMut(Value, &Value)) {
    match v {
        Value::Map(m) => {
            for (k, c) in m.iter() {
                f(k.clone(), c);
            }
        }
        Value::Vec(x) => {
            for (i, c) in x.iter().enumerate() {
                f(Value::Int(i as i64), c);
            }
        }
        Value::List(l) => {
            for (i, c) in l.as_slice().iter().enumerate() {
                f(Value::Int(i as i64), c);
            }
        }
        Value::Atom(a) => {
            let held = a.borrow().clone();
            each_child(&held, f);
        }
        _ => {}
    }
}

fn count(v: &Value, c: &mut Counts, seen: &mut HashSet<usize>) {
    match v {
        Value::Str(_) => c.strings += 1,
        Value::Kw(_) | Value::Sym(_) => c.keywords += 1,
        Value::Int(_) | Value::Float(_) => c.numbers += 1,
        Value::Vec(x) => {
            c.vectors += 1;
            for item in x.iter() {
                count(item, c, seen);
            }
        }
        Value::List(l) => {
            c.lists += 1;
            if seen.insert(std::rc::Rc::as_ptr(&l.items) as usize) {
                for item in l.as_slice() {
                    count(item, c, seen);
                }
            }
        }
        Value::Map(m) => {
            c.maps += 1;
            if seen.insert(std::rc::Rc::as_ptr(m) as usize) {
                for (k, val) in m.iter() {
                    count(k, c, seen);
                    count(val, c, seen);
                }
            }
        }
        Value::Set(s) => {
            c.sets += 1;
            if seen.insert(std::rc::Rc::as_ptr(s) as usize) {
                for item in s.iter() {
                    count(item, c, seen);
                }
            }
        }
        Value::Atom(a) => {
            c.other += 1;
            if seen.insert(std::rc::Rc::as_ptr(a) as usize) {
                count(&a.borrow(), c, seen);
            }
        }
        _ => c.other += 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::value::{Map, from_json};

    fn path(p: &[&str]) -> Vec<Value> {
        p.iter().map(|s| Value::str(s)).collect()
    }

    #[test]
    fn largest_parts_first_with_paths() {
        let v = from_json(&serde_json::json!({
            "score": 3,
            "name": "hero",
            "bullets": (0..500).map(|i| serde_json::json!({"x": i, "y": i})).collect::<Vec<_>>(),
            "level": {"tiles": (0..200).collect::<Vec<_>>(), "title": "one"},
        }));
        let c = census(&v, 5, 4);
        assert!(c.bytes > 0);
        assert_eq!(c.largest[0].path, path(&["bullets"]));
        assert_eq!(c.largest[0].kind, "vector");
        assert_eq!(c.largest[0].items, Some(500));
        assert!(c.largest[0].bytes > c.largest[1].bytes);
        assert!(
            c.largest
                .iter()
                .any(|p| p.path == path(&["level", "tiles"]))
        );
        assert_eq!(c.largest.len(), 4, "parts under 64 bytes are left out");
        // One bullet stands for all 500.
        let items: Vec<&Part> = c
            .largest
            .iter()
            .filter(|p| p.path.len() == 2 && p.path[0] == Value::str("bullets"))
            .collect();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].of, Some(500));
        assert_eq!(c.counts.maps, 1 + 500 + 1);
        assert_eq!(c.counts.vectors, 2);
        assert_eq!(c.counts.numbers, 1 + 1000 + 200);
        // Keys are strings too.
        assert_eq!(c.counts.strings, 4 + 1000 + 2 + 2);
        // A part is never bigger than the whole.
        assert!(c.largest.iter().all(|p| p.bytes <= c.bytes));
    }

    #[test]
    fn scalars_and_empty_values() {
        let c = census(&Value::Int(3), 20, 8);
        assert_eq!((c.bytes, c.largest.len(), c.counts.numbers), (0, 0, 1));
        let c = census(&Value::map(Map::default()), 20, 8);
        assert!(c.largest.is_empty());
        assert_eq!(c.counts.total(), 1);
    }

    #[test]
    fn deep_paths_and_vector_indexes() {
        let v = from_json(&serde_json::json!({"a": {"b": [{"c": "x".repeat(10_000)}]}}));
        let c = census(&v, 20, 8);
        let deepest = c.largest.iter().max_by_key(|p| p.path.len()).unwrap();
        assert_eq!(
            deepest.path,
            vec![
                Value::str("a"),
                Value::str("b"),
                Value::Int(0),
                Value::str("c")
            ]
        );
        assert_eq!(deepest.kind, "string");
        assert_eq!(deepest.items, Some(10_000));
        // Shallow walks stop early.
        assert!(census(&v, 20, 1).largest.iter().all(|p| p.path.len() == 1));
    }
}
