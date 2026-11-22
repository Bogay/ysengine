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

use crate::value::{entry_hash, BuildFx, Value};
use imbl::shared_ptr::RcK;
use imbl::{GenericHashMap, GenericOrdMap};
use std::cell::Cell;

/// The most entries a map keeps as a plain vector.
pub const SMALL: usize = 8;

type Index = GenericHashMap<Value, u64, BuildFx, RcK>;
type Order = GenericOrdMap<u64, (Value, Value), RcK>;

#[derive(Clone)]
pub struct Map {
    repr: Repr,
    hash: Cell<Option<u64>>,
}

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
        Map {
            repr: Repr::Small(Vec::new()),
            hash: Cell::new(None),
        }
    }
}

impl Map {
    pub fn new() -> Map {
        Map::default()
    }

    pub fn with_capacity(n: usize) -> Map {
        Map {
            repr: Repr::Small(Vec::with_capacity(n.min(SMALL))),
            hash: Cell::new(None),
        }
    }

    /// Build a small map from pairs whose keys are known to be distinct.
    pub fn from_distinct_small(pairs: Vec<(Value, Value)>) -> Map {
        debug_assert!(pairs.len() <= SMALL);
        Map {
            repr: Repr::Small(pairs),
            hash: Cell::new(None),
        }
    }

    pub fn len(&self) -> usize {
        match &self.repr {
            Repr::Small(v) => v.len(),
            Repr::Big(b) => b.order.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn get(&self, k: &Value) -> Option<&Value> {
        match &self.repr {
            Repr::Small(v) => v.iter().find(|(x, _)| x == k).map(|(_, v)| v),
            Repr::Big(b) => {
                let n = b.index.get(k)?;
                b.order.get(n).map(|(_, v)| v)
            }
        }
    }

    pub fn get_mut(&mut self, k: &Value) -> Option<&mut Value> {
        self.hash.set(None);
        match &mut self.repr {
            Repr::Small(v) => v.iter_mut().find(|(x, _)| x == k).map(|(_, v)| v),
            Repr::Big(b) => {
                let n = *b.index.get(k)?;
                b.order.get_mut(&n).map(|(_, v)| v)
            }
        }
    }

    pub fn contains_key(&self, k: &Value) -> bool {
        match &self.repr {
            Repr::Small(v) => v.iter().any(|(x, _)| x == k),
            Repr::Big(b) => b.index.contains_key(k),
        }
    }

    /// Order-independent structural hash of all `(k, v)` entries, cached
    /// lazily and updated incrementally on `insert` / `remove` when present.
    pub fn structural_hash(&self) -> u64 {
        if let Some(acc) = self.hash.get() {
            return acc;
        }
        let mut acc = 0u64;
        for (k, v) in self.iter() {
            acc = acc.wrapping_add(entry_hash(k, v));
        }
        self.hash.set(Some(acc));
        acc
    }

    /// Set k to v. An existing key keeps its place; a new one goes last.
    /// Returns the old value.
    pub fn insert(&mut self, k: Value, v: Value) -> Option<Value> {
        let cached = self.hash.get();
        match &mut self.repr {
            Repr::Small(items) => {
                if let Some(slot) = items.iter_mut().find(|(x, _)| *x == k) {
                    if let Some(acc) = cached {
                        let h_old = entry_hash(&k, &slot.1);
                        let h_new = entry_hash(&k, &v);
                        self.hash
                            .set(Some(acc.wrapping_sub(h_old).wrapping_add(h_new)));
                    }
                    return Some(std::mem::replace(&mut slot.1, v));
                }
                if items.len() < SMALL {
                    if let Some(acc) = cached {
                        self.hash.set(Some(acc.wrapping_add(entry_hash(&k, &v))));
                    }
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
                if let Some(acc) = cached {
                    self.hash.set(Some(acc.wrapping_add(entry_hash(&k, &v))));
                }
                big.push(k, v);
                self.repr = Repr::Big(Box::new(big));
                None
            }
            Repr::Big(b) => {
                if let Some(n) = b.index.get(&k) {
                    let slot = b.order.get_mut(n).expect("map order index");
                    if let Some(acc) = cached {
                        let h_old = entry_hash(&k, &slot.1);
                        let h_new = entry_hash(&k, &v);
                        self.hash
                            .set(Some(acc.wrapping_sub(h_old).wrapping_add(h_new)));
                    }
                    return Some(std::mem::replace(&mut slot.1, v));
                }
                if let Some(acc) = cached {
                    self.hash.set(Some(acc.wrapping_add(entry_hash(&k, &v))));
                }
                b.push(k, v);
                None
            }
        }
    }

    /// Remove k, keeping the order of the rest. Returns its value.
    pub fn remove(&mut self, k: &Value) -> Option<Value> {
        let old = match &mut self.repr {
            Repr::Small(items) => {
                let i = items.iter().position(|(x, _)| x == k)?;
                items.remove(i).1
            }
            Repr::Big(b) => {
                let n = b.index.remove(k)?;
                b.order.remove(&n).map(|(_, v)| v)?
            }
        };
        if let Some(acc) = self.hash.get() {
            self.hash.set(Some(acc.wrapping_sub(entry_hash(k, &old))));
        }
        Some(old)
    }

    pub fn iter(&self) -> Iter<'_> {
        match &self.repr {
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
        matches!(self.repr, Repr::Small(_))
    }

    /// Approximate heap bytes retained by this map, deduplicating shared `Rc`s via `seen`.
    pub fn retained_bytes(&self, seen: &mut std::collections::HashSet<usize>) -> usize {
        match &self.repr {
            Repr::Small(v) => {
                let mut total = v.capacity() * std::mem::size_of::<(Value, Value)>();
                for (k, val) in v {
                    total += k.retained_bytes(seen) + val.retained_bytes(seen);
                }
                total
            }
            Repr::Big(b) => {
                let mut total = std::mem::size_of::<Big>() + b.order.len() * 64;
                for (k, val) in b.order.values() {
                    total += k.retained_bytes(seen) + val.retained_bytes(seen);
                }
                total
            }
        }
    }

    /// Approximate heap bytes this map retains on top of `old`, an earlier
    /// version of it; see [`Value::retained_bytes_over`]. A small map copies
    /// its whole vector of pairs on change. A big map copies only the tree
    /// nodes on the paths to changed entries, which `OrdMap::diff` finds
    /// without visiting the nodes the two versions share.
    pub fn retained_bytes_over(&self, old: &Map, seen: &mut std::collections::HashSet<usize>) -> usize {
        use crate::value::IMBL_CHUNK;
        use imbl::ordmap::DiffItem;
        match (&self.repr, &old.repr) {
            (Repr::Big(a), Repr::Big(b)) => {
                let mut total = std::mem::size_of::<Big>();
                let (mut changed, mut added) = (0usize, 0usize);
                for d in b.order.diff(&a.order) {
                    match d {
                        DiffItem::Update { old: (_, (_, ov)), new: (_, (_, v)) } => {
                            changed += 1;
                            total += v.retained_bytes_over(ov, seen);
                        }
                        DiffItem::Add(_, (k, v)) => {
                            changed += 1;
                            added += 1;
                            total += k.retained_bytes(seen) + v.retained_bytes(seen);
                        }
                        DiffItem::Remove(..) => changed += 1,
                    }
                }
                // Each change copies at most one leaf of the order tree
                // (plus its path); there are no more leaves than len / 64.
                let leaves = changed.min(a.order.len().div_ceil(IMBL_CHUNK) + 1);
                total += leaves * (IMBL_CHUNK * std::mem::size_of::<(u64, (Value, Value))>() + 64);
                // Adds and removes also touch the hash index.
                total += added.min(a.index.len()) * 32 * std::mem::size_of::<(Value, u64)>();
                total
            }
            _ => {
                let mut total = match &self.repr {
                    Repr::Small(v) => v.capacity() * std::mem::size_of::<(Value, Value)>(),
                    Repr::Big(b) => std::mem::size_of::<Big>() + b.order.len() * 64,
                };
                for (k, v) in self.iter() {
                    total += match old.get(k) {
                        Some(o) => v.retained_bytes_over(o, seen),
                        None => k.retained_bytes(seen) + v.retained_bytes(seen),
                    };
                }
                total
            }
        }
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

    fn uncached_hash(m: &Map) -> u64 {
        let fresh: Map = m.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        fresh.structural_hash()
    }

    #[test]
    fn cached_hash_matches_uncached_across_mutations() {
        // Small map: cache, update, insert, remove.
        let mut small = Map::new();
        for i in 0..4 {
            small.insert(int(i), int(i * 10));
        }
        let h_small = small.structural_hash();
        assert_eq!(h_small, uncached_hash(&small));
        small.insert(int(2), int(99));
        assert_eq!(small.structural_hash(), uncached_hash(&small));
        small.insert(int(4), int(40));
        assert_eq!(small.structural_hash(), uncached_hash(&small));
        small.remove(&int(1));
        assert_eq!(small.structural_hash(), uncached_hash(&small));

        // Promote Small -> Big while cached.
        let mut m = Map::new();
        for i in 0..SMALL as i64 {
            m.insert(int(i), int(i * 3));
        }
        assert!(m.is_small());
        let h_before_promote = m.structural_hash();
        assert_eq!(h_before_promote, uncached_hash(&m));

        for i in (SMALL as i64)..40 {
            m.insert(int(i), int(i * 3));
            assert_eq!(m.structural_hash(), uncached_hash(&m));
        }
        assert!(!m.is_small());

        // Cloned snapshot retains its own cached hash while mutant updates incrementally.
        let snap = m.clone();
        let snap_h = snap.structural_hash();

        assert_eq!(m.insert(int(15), int(-1)), Some(int(45)));
        assert_eq!(m.structural_hash(), uncached_hash(&m));

        assert_eq!(m.insert(int(100), int(777)), None);
        assert_eq!(m.structural_hash(), uncached_hash(&m));

        assert_eq!(m.remove(&int(0)), Some(int(0)));
        assert_eq!(m.structural_hash(), uncached_hash(&m));

        assert_eq!(m.remove(&int(999)), None);
        assert_eq!(m.structural_hash(), uncached_hash(&m));

        // get_mut invalidates cache and recomputes cleanly.
        *m.get_mut(&int(20)).unwrap() = int(12345);
        assert_eq!(m.structural_hash(), uncached_hash(&m));

        assert_eq!(snap.structural_hash(), snap_h);
    }

    #[test]
    fn cached_hash_parity_with_value_hash() {
        use std::hash::{Hash, Hasher};
        use std::rc::Rc;

        fn hash_val(v: &Value) -> u64 {
            let mut h = crate::value::FxHasher::default();
            v.hash(&mut h);
            h.finish()
        }

        let mut inner = Map::new();
        inner.insert(Value::kw("neg_zero"), Value::Float(-0.0));
        inner.insert(Value::kw("two_f"), Value::Float(2.0));
        inner.insert(Value::kw("two_i"), Value::Int(2));

        let mut outer = Map::new();
        outer.insert(Value::kw("nested"), Value::Map(Rc::new(inner.clone())));
        outer.insert(
            Value::kw("vec"),
            Value::Vec(vec![Value::Int(1), Value::Int(2)].into()),
        );

        let v_uncached = Value::Map(Rc::new(outer.clone()));
        let h1 = hash_val(&v_uncached);
        // Second call hits the populated cache on both outer and inner.
        let h2 = hash_val(&v_uncached);
        assert_eq!(h1, h2);

        // Float(-0.0) and Float(0.0) hash identically; Int(2) and Float(2.0) differ.
        let mut inner_zero = inner.clone();
        inner_zero.insert(Value::kw("neg_zero"), Value::Float(0.0));
        let mut outer_zero = outer.clone();
        outer_zero.insert(Value::kw("nested"), Value::Map(Rc::new(inner_zero)));
        assert_eq!(hash_val(&Value::Map(Rc::new(outer_zero))), h1);

        let mut inner_diff = inner;
        inner_diff.insert(Value::kw("two_f"), Value::Int(2));
        let mut outer_diff = outer;
        outer_diff.insert(Value::kw("nested"), Value::Map(Rc::new(inner_diff)));
        assert_ne!(hash_val(&Value::Map(Rc::new(outer_diff))), h1);
    }

    #[test]
    fn bytes_over_an_earlier_version_count_only_what_changed() {
        use std::collections::HashSet;
        let entity = |i: i64| {
            let mut e = Map::new();
            e.insert(Value::kw("x"), int(i));
            Value::Map(std::rc::Rc::new(e))
        };
        // A big map of 5000 entities and a vector of the same.
        let mut big = Map::new();
        for i in 0..5000 {
            big.insert(int(i), entity(i));
        }
        let vec: imbl::Vector<Value> = (0..5000).map(entity).collect();
        let old = Value::map(big.clone());
        let old_vec = Value::Vec(vec.clone());
        let whole = old.retained_bytes(&mut HashSet::new());

        // Unchanged (shared) versions cost nothing.
        assert_eq!(old.clone().retained_bytes_over(&old, &mut HashSet::new()), 0);
        assert_eq!(old_vec.clone().retained_bytes_over(&old_vec, &mut HashSet::new()), 0);

        // One changed entity costs a node or two, not the whole map.
        let mut big2 = big.clone();
        big2.insert(int(17), entity(-1));
        let one = Value::map(big2).retained_bytes_over(&old, &mut HashSet::new());
        assert!(one > 0 && one < whole / 50, "one change {one} B of {whole} B");
        let mut vec2 = vec.clone();
        vec2.set(17, entity(-1));
        let one_vec = Value::Vec(vec2).retained_bytes_over(&old_vec, &mut HashSet::new());
        assert!(one_vec > 0 && one_vec < whole / 50, "one change {one_vec} B of {whole} B");

        // An added entity costs about as much as a changed one.
        let mut big3 = big.clone();
        big3.insert(int(9999), entity(9999));
        let added = Value::map(big3).retained_bytes_over(&old, &mut HashSet::new());
        assert!(added > 0 && added < whole / 20, "one add {added} B of {whole} B");
    }
}
