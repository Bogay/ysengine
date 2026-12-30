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
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Slots per imbl HAMT node.
const HAMT_SLOTS: usize = 32;
/// Bytes of an imbl HAMT node: 32 slots, each a key with its insertion
/// number and hash, or a child (for `retained_bytes`).
const HAMT_NODE_BYTES: usize = HAMT_SLOTS * (std::mem::size_of::<Value>() + 24) + 32;
/// Entries per imbl OrdMap (B-tree) node.
const ORD_CHUNK: usize = 64;
/// Bytes between the first and last entry slots of one OrdMap node.
const ORD_NODE_SPAN: usize = ORD_CHUNK * std::mem::size_of::<(u64, (Value, Value))>();
/// Bytes of one OrdMap node: its entry slots and child pointers (about
/// 9.8 KB by the allocator).
const ORD_NODE_BYTES: usize = ORD_NODE_SPAN + (ORD_CHUNK + 1) * 16 + 64;
/// Bytes a big map spends per entry in its two trees' nodes, which are
/// about half full (`retained_bytes`).
const BIG_ENTRY_BYTES: usize = HAMT_NODE_BYTES / 2 + 2 * (8 + std::mem::size_of::<(Value, Value)>());

/// Levels of a tree with `fanout` children per node holding `len` entries.
fn tree_depth(len: usize, fanout: usize) -> usize {
    let (mut depth, mut cap) = (1, fanout);
    while cap < len {
        depth += 1;
        cap = cap.saturating_mul(fanout);
    }
    depth
}

/// The most entries a map keeps as a plain vector.
pub const SMALL: usize = 32;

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

/// What one `f.x` in VM code last found (`Map::get_sym_cached`).
pub struct FieldCache {
    slot: Cell<u32>,
    /// The key's string, by address (null: nothing cached yet).
    key: Cell<*const u8>,
    kind: Cell<u8>,
    keep: RefCell<Value>,
}

impl Default for FieldCache {
    fn default() -> Self {
        FieldCache {
            slot: Cell::new(0),
            key: Cell::new(std::ptr::null()),
            kind: Cell::new(0),
            keep: RefCell::new(Value::Nil),
        }
    }
}

const SYM: u8 = 1;
const STR: u8 = 2;
const KW: u8 = 3;

/// A string, symbol or keyword key: its string's address and its kind.
#[inline]
fn key_id(x: &Value) -> Option<(*const u8, u8)> {
    match x {
        Value::Sym(s) => Some((s.as_ptr(), SYM)),
        Value::Str(s) => Some((s.as_ptr(), STR)),
        Value::Kw(s) => Some((s.as_ptr(), KW)),
        _ => None,
    }
}

/// A small map's entry for `get+` with the symbol k (see `Map::get_sym_cached`).
#[inline]
fn small_sym<'a>(v: &'a [(Value, Value)], k: &str, cache: &FieldCache) -> Option<&'a Value> {
    let i = cache.slot.get() as usize;
    if let Some((x, val)) = v.get(i)
        && let Some((p, kind)) = key_id(x)
        && p == cache.key.get()
        && kind == cache.kind.get()
        && match kind {
            SYM => true,
            STR => v.iter().all(|(x, _)| !matches!(x, Value::Sym(_))),
            _ => v.iter().all(|(x, _)| !matches!(x, Value::Sym(_) | Value::Str(_))),
        }
    {
        return Some(val);
    }
    // The search `get_sym` does, keeping the slot.
    let (mut s_hit, mut kw_hit) = (None, None);
    let mut hit = None;
    for (n, (x, _)) in v.iter().enumerate() {
        match x {
            Value::Sym(s) if &**s == k => {
                hit = Some(n);
                break;
            }
            Value::Str(s) if s_hit.is_none() && &**s == k => s_hit = Some(n),
            Value::Kw(s) if kw_hit.is_none() && &**s == k => kw_hit = Some(n),
            _ => {}
        }
    }
    let (x, val) = &v[hit.or(s_hit).or(kw_hit)?];
    let (p, kind) = key_id(x).expect("a string, symbol or keyword key");
    cache.slot.set(hit.or(s_hit).or(kw_hit)? as u32);
    cache.key.set(p);
    cache.kind.set(kind);
    // Hold the key, so its string can't be freed and another take its
    // address while the cache names it.
    *cache.keep.borrow_mut() = x.clone();
    Some(val)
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
    /// There must be at most `SMALL` of them; use `from_distinct` otherwise.
    pub fn from_distinct_small(pairs: Vec<(Value, Value)>) -> Map {
        debug_assert!(pairs.len() <= SMALL);
        Map {
            repr: Repr::Small(pairs),
            hash: Cell::new(None),
        }
    }

    /// Build a map from pairs whose keys are known to be distinct, of any
    /// length: the vector as it is up to `SMALL`, the big form past it.
    pub fn from_distinct(pairs: Vec<(Value, Value)>) -> Map {
        if pairs.len() <= SMALL {
            return Map::from_distinct_small(pairs);
        }
        let mut big = Big {
            index: Index::with_hasher(BuildFx::default()),
            order: Order::new(),
            next: 0,
        };
        for (k, v) in pairs {
            debug_assert!(!big.index.contains_key(&k), "from_distinct: duplicate key");
            big.push(k, v);
        }
        Map {
            repr: Repr::Big(Box::new(big)),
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

    /// `get+ m 'k` (`m.k`) on a small map, in one pass: a symbol key wins,
    /// then a string, then a keyword, as `get+` looks them up. None for a
    /// big map (`get+` looks those up itself).
    pub fn get_sym(&self, k: &str) -> Option<Value> {
        let Repr::Small(v) = &self.repr else { return None };
        let mut s_hit = None;
        let mut kw_hit = None;
        for (x, val) in v {
            match x {
                Value::Str(s) if s_hit.is_none() && &**s == k => s_hit = Some(val),
                Value::Sym(s) if &**s == k => return Some(val.clone()),
                Value::Kw(s) if kw_hit.is_none() && &**s == k => kw_hit = Some(val),
                _ => {}
            }
        }
        Some(s_hit.or(kw_hit).cloned().unwrap_or(Value::Nil))
    }

    /// `get_sym` through an inline cache (`FieldCache`, one per `f.x` in
    /// VM code). A hit is a small map whose key at the cached slot is the
    /// very string the cache saw (the same `Rc`), with no key of a kind that
    /// `get+` would prefer: then the answer is that slot's value, with no key
    /// compares. Maps made at the same place share their key strings, so a
    /// field read over many entities hits. A miss searches as `get_sym` does
    /// and remembers what it found. None for a big map, as `get_sym`.
    pub fn get_sym_cached(&self, k: &str, cache: &FieldCache) -> Option<Value> {
        let Repr::Small(v) = &self.repr else { return None };
        Some(small_sym(v, k, cache).cloned().unwrap_or(Value::Nil))
    }

    /// What `get+` finds for the symbol k in a map of any size, by reference.
    pub fn sym_ref(&self, k: &Rc<str>, cache: &FieldCache) -> Option<&Value> {
        match &self.repr {
            Repr::Small(v) => small_sym(v, k, cache),
            Repr::Big(_) => self
                .get(&Value::Sym(k.clone()))
                .or_else(|| self.get(&Value::Str(k.clone())))
                .or_else(|| self.get(&Value::Kw(k.clone()))),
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
    /// lazily. `insert` / `remove` keep a cached hash up to date when that
    /// costs O(1) and drop it otherwise (see `adjust`), so the desync check
    /// can hash the whole state every tick for about the cost of what changed.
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
                    self.hash.set(adjust(cached, Some((&k, &slot.1)), Some((&k, &v))));
                    return Some(std::mem::replace(&mut slot.1, v));
                }
                if items.len() < SMALL {
                    self.hash.set(adjust(cached, None, Some((&k, &v))));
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
                self.hash.set(adjust(cached, None, Some((&k, &v))));
                big.push(k, v);
                self.repr = Repr::Big(Box::new(big));
                None
            }
            Repr::Big(b) => {
                if let Some(n) = b.index.get(&k) {
                    let slot = b.order.get_mut(n).expect("map order index");
                    self.hash.set(adjust(cached, Some((&k, &slot.1)), Some((&k, &v))));
                    return Some(std::mem::replace(&mut slot.1, v));
                }
                self.hash.set(adjust(cached, None, Some((&k, &v))));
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
        self.hash.set(adjust(self.hash.get(), Some((k, &old)), None));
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
                // Both indexes are persistent trees whose nodes versions of
                // the map share. An entry counts once, by its address in its
                // node: an assoc copies the nodes on its path, and the entries
                // in them are new. Ordered entries sit in B-tree nodes about
                // half full; hash entries in HAMT nodes allocated whole (32
                // slots), which hold a couple of entries each in practice.
                let per_hash_entry = HAMT_NODE_BYTES / 2;
                let per_order_entry = BIG_ENTRY_BYTES - per_hash_entry;
                let mut total = std::mem::size_of::<Big>();
                for (k, i) in b.index.iter() {
                    if seen.insert(i as *const u64 as usize) {
                        total += per_hash_entry;
                        total += k.retained_bytes(seen);
                    }
                }
                for pair in b.order.values() {
                    if seen.insert(pair as *const (Value, Value) as usize) {
                        total += per_order_entry;
                        total += pair.0.retained_bytes(seen) + pair.1.retained_bytes(seen);
                    }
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
        use imbl::ordmap::DiffItem;
        match (&self.repr, &old.repr) {
            (Repr::Big(a), Repr::Big(b)) => {
                let mut total = std::mem::size_of::<Big>();
                // Where the changed entries sit in the new order tree: entries
                // closer together than one node's slots share a copied node.
                let mut slots = Vec::new();
                let (mut removed, mut hashed) = (false, 0usize);
                for d in b.order.diff(&a.order) {
                    match d {
                        DiffItem::Update { old: (_, (_, ov)), new: (_, pair) } => {
                            slots.push(pair as *const (Value, Value) as usize);
                            total += pair.1.retained_bytes_over(ov, seen);
                        }
                        DiffItem::Add(_, pair) => {
                            slots.push(pair as *const (Value, Value) as usize);
                            hashed += 1;
                            total += pair.0.retained_bytes(seen) + pair.1.retained_bytes(seen);
                        }
                        DiffItem::Remove(..) => {
                            removed = true;
                            hashed += 1;
                        }
                    }
                }
                slots.sort_unstable();
                let mut nodes = slots.windows(2).filter(|w| w[1] - w[0] >= ORD_NODE_SPAN).count();
                if !slots.is_empty() || removed {
                    nodes += 1;
                }
                if nodes > 0 {
                    // Each copied leaf, plus the branches on the path to the root.
                    total += (nodes + tree_depth(a.order.len(), ORD_CHUNK) - 1) * ORD_NODE_BYTES;
                }
                if hashed > 0 {
                    // Adds and removes copy the hash index's path too.
                    let more = (hashed - 1).min(a.index.len() / HAMT_SLOTS);
                    total += (tree_depth(a.index.len(), HAMT_SLOTS) + more) * HAMT_NODE_BYTES;
                }
                total
            }
            _ => {
                let mut total = match &self.repr {
                    Repr::Small(v) => v.capacity() * std::mem::size_of::<(Value, Value)>(),
                    Repr::Big(b) => std::mem::size_of::<Big>() + b.order.len() * BIG_ENTRY_BYTES,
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

/// A cached map hash after an entry `old` leaves and `new` comes in, when
/// both entries hash in O(1): scalars and maps whose hash is cached. A
/// vector, a set or a map not hashed yet would have to be walked whole, so
/// the cache is dropped instead and the next `structural_hash` sums the
/// entries again (each nested map still answers from its own cache). Keeping
/// it up to date eagerly made every `assoc` into a hashed state walk the
/// vectors it replaced: `update-in` on every 10th of 5000 entities went
/// from 2 ms to 45 ms once the desync check had hashed the state.
fn adjust(cached: Option<u64>, old: Option<(&Value, &Value)>, new: Option<(&Value, &Value)>) -> Option<u64> {
    let quick = |e: Option<(&Value, &Value)>| match e {
        None => Some(0),
        Some((k, v)) => (hashes_quickly(k) && hashes_quickly(v)).then(|| entry_hash(k, v)),
    };
    Some(cached?.wrapping_sub(quick(old)?).wrapping_add(quick(new)?))
}

/// Whether hashing `v` costs O(1) (a string's length aside).
fn hashes_quickly(v: &Value) -> bool {
    match v {
        Value::Nil
        | Value::Bool(_)
        | Value::Int(_)
        | Value::Float(_)
        | Value::Str(_)
        | Value::Kw(_)
        | Value::Sym(_) => true,
        Value::Map(m) => m.hash.get().is_some(),
        _ => false,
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

    #[test]
    fn from_distinct_matches_inserts_at_any_length() {
        for n in [0, 1, SMALL, SMALL + 1, 11, 40] {
            let pairs: Vec<_> = (0..n as i64).map(|i| (int(i), int(i * 7))).collect();
            let m = Map::from_distinct(pairs.clone());
            let ins: Map = pairs.into_iter().collect();
            assert_eq!(m.is_small(), n <= SMALL, "n = {n}");
            assert_eq!(m.len(), n);
            assert_eq!(m.structural_hash(), ins.structural_hash());
            assert!(m.iter().eq(ins.iter()), "same order, n = {n}");
            for i in 0..n as i64 {
                assert_eq!(m.get(&int(i)), Some(&int(i * 7)));
            }
        }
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
    fn cached_hash_is_dropped_rather_than_walking_big_values() {
        use std::rc::Rc;
        let big: Value = Value::Vec((0..1000).map(int).collect());
        let mut fresh = Map::new();
        fresh.insert(int(1), int(2));
        let fresh = Value::Map(Rc::new(fresh));

        let mut m = Map::new();
        m.insert(int(0), big.clone());
        m.insert(int(1), int(1));
        m.structural_hash();
        // A scalar keeps the cache up to date.
        m.insert(int(1), int(5));
        assert_eq!(m.hash.get(), Some(uncached_hash(&m)));
        // Replacing or adding a vector, or a map not hashed yet, drops it.
        m.insert(int(0), big.clone());
        assert_eq!(m.hash.get(), None);
        assert_eq!(m.structural_hash(), uncached_hash(&m));
        m.insert(int(2), fresh.clone());
        assert_eq!(m.hash.get(), None);
        assert_eq!(m.structural_hash(), uncached_hash(&m));
        // Once that map is hashed (just now, as part of m), it is quick.
        m.insert(int(3), fresh);
        assert_eq!(m.hash.get(), Some(uncached_hash(&m)));
        // Removing a vector drops it too, and the sum comes back right.
        m.remove(&int(0));
        assert_eq!(m.hash.get(), None);
        assert_eq!(m.structural_hash(), uncached_hash(&m));
        // A map promoted to the big form keeps the same rules.
        for i in 10..40 {
            m.insert(int(i), if i % 7 == 0 { big.clone() } else { int(i) });
            assert_eq!(m.structural_hash(), uncached_hash(&m));
        }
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
        let vec: crate::vector::Vector = (0..5000).map(entity).collect();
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
