//! The map behind `Value::Map`: persistent and insertion-ordered at every
//! size (design decision D2).
//!
//! - Up to [`SMALL`] entries it is a plain vector of pairs searched in
//!   order, like Clojure's array-map. Most game maps (positions, entities,
//!   options) are this small, and a scan beats hashing them.
//! - Past that it is a hash index (key -> insertion number) plus an ordered
//!   index (insertion number -> pair), both persistent trees. `assoc` on a
//!   shared big map copies O(log n) nodes instead of the whole map, which
//!   matters for big maps keyed by id that change every tick.
//!
//! Iteration is in insertion order. Re-inserting an existing key keeps its
//! place; removing a key and adding it again moves it to the end.

use crate::value::{BuildFx, Value};
use imbl::shared_ptr::RcK;
use imbl::{GenericHashMap, GenericOrdMap};

/// The most entries a map keeps as a plain vector.
pub const SMALL: usize = 8;

type Index = GenericHashMap<Value, u64, BuildFx, RcK>;
type Order = GenericOrdMap<u64, (Value, Value), RcK>;

#[derive(Clone)]
pub struct Map(Repr);

#[derive(Clone)]
enum Repr {
    Small(Vec<(Value, Value)>),
    Big(Box<Big>),
}

#[derive(Clone)]
struct Big {
    index: Index,
    order: Order,
    next: u64,
}

impl Default for Map {
    fn default() -> Self {
        Map(Repr::Small(Vec::new()))
    }
}

impl Map {
    pub fn new() -> Map {
        Map::default()
    }

    pub fn with_capacity(n: usize) -> Map {
        Map(Repr::Small(Vec::with_capacity(n.min(SMALL))))
    }

    /// Build a small map from pairs whose keys are known to be distinct.
    pub fn from_distinct_small(pairs: Vec<(Value, Value)>) -> Map {
        debug_assert!(pairs.len() <= SMALL);
        Map(Repr::Small(pairs))
    }

    pub fn len(&self) -> usize {
        match &self.0 {
            Repr::Small(v) => v.len(),
            Repr::Big(b) => b.order.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn get(&self, k: &Value) -> Option<&Value> {
        match &self.0 {
            Repr::Small(v) => v.iter().find(|(x, _)| x == k).map(|(_, v)| v),
            Repr::Big(b) => {
                let n = b.index.get(k)?;
                b.order.get(n).map(|(_, v)| v)
            }
        }
    }

    pub fn get_mut(&mut self, k: &Value) -> Option<&mut Value> {
        match &mut self.0 {
            Repr::Small(v) => v.iter_mut().find(|(x, _)| x == k).map(|(_, v)| v),
            Repr::Big(b) => {
                let n = *b.index.get(k)?;
                b.order.get_mut(&n).map(|(_, v)| v)
            }
        }
    }

    pub fn contains_key(&self, k: &Value) -> bool {
        match &self.0 {
            Repr::Small(v) => v.iter().any(|(x, _)| x == k),
            Repr::Big(b) => b.index.contains_key(k),
        }
    }

    /// Set k to v. An existing key keeps its place; a new one goes last.
    /// Returns the old value.
    pub fn insert(&mut self, k: Value, v: Value) -> Option<Value> {
        match &mut self.0 {
            Repr::Small(items) => {
                if let Some(slot) = items.iter_mut().find(|(x, _)| *x == k) {
                    return Some(std::mem::replace(&mut slot.1, v));
                }
                if items.len() < SMALL {
                    items.push((k, v));
                    return None;
                }
                let mut big = Big {
                    index: Index::with_hasher(BuildFx::default()),
                    order: Order::new(),
                    next: 0,
                };
                for (k, v) in items.drain(..) {
                    big.push(k, v);
                }
                big.push(k, v);
                self.0 = Repr::Big(Box::new(big));
                None
            }
            Repr::Big(b) => {
                if let Some(n) = b.index.get(&k) {
                    let slot = b.order.get_mut(n).expect("map order index");
                    return Some(std::mem::replace(&mut slot.1, v));
                }
                b.push(k, v);
                None
            }
        }
    }

    /// Remove k, keeping the order of the rest. Returns its value.
    pub fn remove(&mut self, k: &Value) -> Option<Value> {
        match &mut self.0 {
            Repr::Small(items) => {
                let i = items.iter().position(|(x, _)| x == k)?;
                Some(items.remove(i).1)
            }
            Repr::Big(b) => {
                let n = b.index.remove(k)?;
                b.order.remove(&n).map(|(_, v)| v)
            }
        }
    }

    pub fn iter(&self) -> Iter<'_> {
        match &self.0 {
            Repr::Small(v) => Iter::Small(v.iter()),
            Repr::Big(b) => Iter::Big(b.order.values()),
        }
    }

    pub fn keys(&self) -> impl Iterator<Item = &Value> {
        self.iter().map(|(k, _)| k)
    }

    pub fn values(&self) -> impl Iterator<Item = &Value> {
        self.iter().map(|(_, v)| v)
    }

    /// The first entry in insertion order.
    pub fn first(&self) -> Option<(&Value, &Value)> {
        self.iter().next()
    }

    /// True when the map is stored as a plain vector (tests and benches).
    pub fn is_small(&self) -> bool {
        matches!(self.0, Repr::Small(_))
    }
}

impl Big {
    fn push(&mut self, k: Value, v: Value) {
        let n = self.next;
        self.next += 1;
        self.index.insert(k.clone(), n);
        self.order.insert(n, (k, v));
    }
}

pub enum Iter<'a> {
    Small(std::slice::Iter<'a, (Value, Value)>),
    Big(imbl::ordmap::Values<'a, u64, (Value, Value), RcK>),
}

impl<'a> Iterator for Iter<'a> {
    type Item = (&'a Value, &'a Value);
    fn next(&mut self) -> Option<Self::Item> {
        match self {
            Iter::Small(it) => it.next().map(|(k, v)| (k, v)),
            Iter::Big(it) => it.next().map(|(k, v)| (k, v)),
        }
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        match self {
            Iter::Small(it) => it.size_hint(),
            Iter::Big(it) => it.size_hint(),
        }
    }
}

impl FromIterator<(Value, Value)> for Map {
    fn from_iter<I: IntoIterator<Item = (Value, Value)>>(it: I) -> Map {
        let mut m = Map::new();
        m.extend(it);
        m
    }
}

impl Extend<(Value, Value)> for Map {
    fn extend<I: IntoIterator<Item = (Value, Value)>>(&mut self, it: I) {
        for (k, v) in it {
            self.insert(k, v);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn int(i: i64) -> Value {
        Value::Int(i)
    }

    fn keys(m: &Map) -> Vec<i64> {
        m.keys()
            .map(|k| match k {
                Value::Int(i) => *i,
                _ => panic!(),
            })
            .collect()
    }

    #[test]
    fn keeps_insertion_order_across_the_small_big_switch() {
        let mut m = Map::new();
        for i in (0..40).rev() {
            m.insert(int(i), int(i * 10));
            assert_eq!(m.is_small(), m.len() <= SMALL);
        }
        assert_eq!(keys(&m), (0..40).rev().collect::<Vec<_>>());
        // Re-inserting keeps the place.
        m.insert(int(20), int(-1));
        assert_eq!(keys(&m)[19], 20);
        assert_eq!(m.get(&int(20)), Some(&int(-1)));
        // Remove then add moves it last.
        assert_eq!(m.remove(&int(20)), Some(int(-1)));
        assert!(!m.contains_key(&int(20)));
        m.insert(int(20), int(5));
        assert_eq!(*keys(&m).last().unwrap(), 20);
        assert_eq!(m.len(), 40);
    }

    #[test]
    fn copies_are_independent() {
        let mut a: Map = (0..100).map(|i| (int(i), int(i))).collect();
        let b = a.clone();
        a.insert(int(5), int(500));
        a.remove(&int(6));
        a.insert(int(1000), int(1));
        assert_eq!(b.get(&int(5)), Some(&int(5)));
        assert_eq!(b.get(&int(6)), Some(&int(6)));
        assert_eq!(b.len(), 100);
        assert_eq!(a.len(), 100);
        assert_eq!(a.get(&int(5)), Some(&int(500)));
    }

    #[test]
    fn string_keys_and_small_removal() {
        let mut m = Map::new();
        for k in ["x", "y", "w", "h"] {
            m.insert(Value::str(k), Value::Nil);
        }
        m.remove(&Value::str("y"));
        let ks: Vec<String> = m.keys().map(crate::value::pr_str).collect();
        assert_eq!(ks, ["\"x\"", "\"w\"", "\"h\""]);
    }
}
