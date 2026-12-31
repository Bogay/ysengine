//! Read-only access to a view's draw commands, whatever holds them.
//!
//! The renderer (crates/gay-render/src/draw/, crates/gay-render/src/mesh.rs) reads commands through [`Node`]
//! instead of `serde_json::Value`, so a view can be drawn straight from the
//! values the YS runtime made (ysc's `Value`, crates/gay-core/src/view.rs) without turning it
//! into JSON first. JSON views (hosted games, the browser) implement it
//! too. Every implementation answers as the JSON of the same value would: a
//! node is null exactly where its JSON is `null`, and so on.

use std::borrow::Cow;

/// One value of a view, by reference (`Copy`, so cheap to pass around).
pub trait Node<'a>: Copy + 'a {
    /// A list's items, in order.
    type Items: Iterator<Item = Self>;
    /// A map's entries, in order.
    type Entries: Iterator<Item = (Cow<'a, str>, Self)>;

    /// A map's value for key `k` (None: not a map, or no such key).
    fn get(self, k: &str) -> Option<Self>;
    fn as_str(self) -> Option<&'a str>;
    /// A number as f64 (None: not a number).
    fn as_f64(self) -> Option<f64>;
    /// A whole number of 0 or more (None for floats, as in serde_json).
    fn as_u64(self) -> Option<u64>;
    fn as_bool(self) -> Option<bool>;
    fn is_null(self) -> bool;
    /// A list's items (None: not a list).
    fn items(self) -> Option<Self::Items>;
    /// A list's length (None: not a list).
    fn len(self) -> Option<usize>;
    /// A map's entries (None: not a map).
    fn entries(self) -> Option<Self::Entries>;
    /// The same value as JSON, for the few places that keep or print one.
    fn to_json(self) -> serde_json::Value;

    /// Where a list lives in memory, when it is one that stays as it is
    /// while something holds it (`hold`): two lists at one place are the
    /// same one.
    fn address(self) -> Option<usize> {
        None
    }
    /// A hold on such a list.
    fn hold(self) -> Option<std::rc::Rc<dyn std::any::Any>> {
        None
    }

    /// A list of numbers as f32s, for one that can be read in one go. None: read
    /// its `items`, which says nothing about what is in it.
    fn numbers(self) -> Option<Vec<f32>> {
        None
    }

    fn is_map(self) -> bool {
        self.entries().is_some()
    }
    fn is_list(self) -> bool {
        self.len().is_some()
    }
    fn is_number(self) -> bool {
        self.as_f64().is_some()
    }
    /// A list's i-th item.
    fn at(self, i: usize) -> Option<Self> {
        self.items()?.nth(i)
    }
}

impl<'a> Node<'a> for &'a serde_json::Value {
    type Items = std::slice::Iter<'a, serde_json::Value>;
    type Entries = std::iter::Map<
        serde_json::map::Iter<'a>,
        fn((&'a String, &'a serde_json::Value)) -> (Cow<'a, str>, &'a serde_json::Value),
    >;

    fn get(self, k: &str) -> Option<Self> {
        self.as_object()?.get(k)
    }
    fn as_str(self) -> Option<&'a str> {
        serde_json::Value::as_str(self)
    }
    fn as_f64(self) -> Option<f64> {
        serde_json::Value::as_f64(self)
    }
    fn as_u64(self) -> Option<u64> {
        serde_json::Value::as_u64(self)
    }
    fn as_bool(self) -> Option<bool> {
        serde_json::Value::as_bool(self)
    }
    fn is_null(self) -> bool {
        serde_json::Value::is_null(self)
    }
    fn items(self) -> Option<Self::Items> {
        self.as_array().map(|a| a.iter())
    }
    fn len(self) -> Option<usize> {
        self.as_array().map(Vec::len)
    }
    fn entries(self) -> Option<Self::Entries> {
        self.as_object().map(|m| m.iter().map((|(k, v): (&'a String, &'a serde_json::Value)| (Cow::Borrowed(k.as_str()), v)) as fn(_) -> _))
    }
    fn to_json(self) -> serde_json::Value {
        self.clone()
    }
    fn at(self, i: usize) -> Option<Self> {
        self.as_array()?.get(i)
    }
}

/// A list of numbers as f32s, skipping what isn't a number (empty when `v`
/// is not a list).
pub fn nums<'a, N: Node<'a>>(v: Option<N>) -> Vec<f32> {
    if let Some(all) = v.and_then(N::numbers) {
        return all;
    }
    v.and_then(N::items).map(|a| a.filter_map(N::as_f64).map(|x| x as f32).collect()).unwrap_or_default()
}

/// The first `K` numbers of a list of exactly `K` numbers (after skipping
/// what isn't a number, as `nums` does), without allocating.
pub fn fixed<'a, N: Node<'a>, const K: usize>(v: Option<N>) -> Option<[f32; K]> {
    let mut out = [0.0; K];
    let mut n = 0;
    for x in v?.items()?.filter_map(N::as_f64) {
        if n == K {
            return None;
        }
        out[n] = x as f32;
        n += 1;
    }
    (n == K).then_some(out)
}

/// Draw commands in a view, counting the ones inside groups.
pub fn count_commands<'v, N: Node<'v>>(view: impl IntoIterator<Item = N>) -> usize {
    view.into_iter()
        .map(|c| match c.get("group").and_then(N::items) {
            Some(g) => 1 + count_commands(g),
            None => 1,
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn counts_grouped_commands() {
        let v = vec![json!({"rect": [0, 0, 1, 1]}), json!({"group": [{"text": "a"}, {"group": [{"rect": [0, 0, 1, 1]}]}]})];
        assert_eq!(count_commands(&v), 5);
    }
}
