//! ysc's map against a model: any run of inserts and removes, across the
//! switch from the small form (a vector, up to `SMALL` entries) to the big
//! one and back down, gives the entries, order, length and hash a plain
//! vector of pairs would. #252 was a small map built past `SMALL`.

use proptest::prelude::*;
use gay_ys::map::{Map, SMALL};
use gay_ys::value::Value;

#[derive(Debug, Clone)]
enum Op {
    Insert(i64, i64),
    Remove(i64),
}

fn op() -> impl Strategy<Value = Op> {
    // Keys from a range twice SMALL wide, so runs cross the switch often.
    let keys = 0..(2 * SMALL as i64 + 2);
    prop_oneof![
        3 => (keys.clone(), any::<i64>()).prop_map(|(k, v)| Op::Insert(k, v)),
        1 => keys.prop_map(Op::Remove),
    ]
}

fn key(k: i64) -> Value {
    // Ints and strings, which hash and compare differently.
    if k % 3 == 0 { Value::Str(format!("k{k}").into()) } else { Value::Int(k) }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2000))]

    #[test]
    fn a_map_acts_like_a_vector_of_pairs(ops in prop::collection::vec(op(), 0..64)) {
        let mut m = Map::new();
        let mut model: Vec<(i64, i64)> = Vec::new();
        for op in ops {
            match op {
                Op::Insert(k, v) => {
                    let old = m.insert(key(k), Value::Int(v));
                    let want = match model.iter_mut().find(|(x, _)| *x == k) {
                        Some(slot) => Some(std::mem::replace(&mut slot.1, v)),
                        None => { model.push((k, v)); None }
                    };
                    prop_assert_eq!(old, want.map(Value::Int));
                }
                Op::Remove(k) => {
                    let old = m.remove(&key(k));
                    let want = model.iter().position(|(x, _)| *x == k).map(|i| model.remove(i).1);
                    prop_assert_eq!(old, want.map(Value::Int));
                }
            }
            // The cached hash (kept up to date on each change) is the hash of
            // the same entries built fresh, and the length and order match.
            prop_assert_eq!(m.len(), model.len());
            if m.len() > SMALL {
                prop_assert!(!m.is_small());
            }
            let got: Vec<(Value, Value)> = m.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
            let want: Vec<(Value, Value)> = model.iter().map(|(k, v)| (key(*k), Value::Int(*v))).collect();
            prop_assert_eq!(&got, &want);
            prop_assert_eq!(m.structural_hash(), Map::from_distinct(want.clone()).structural_hash());
            for (k, v) in &model {
                prop_assert_eq!(m.get(&key(*k)), Some(&Value::Int(*v)));
            }
        }
    }

    #[test]
    fn from_distinct_is_small_exactly_up_to_small(n in 0..(3 * SMALL)) {
        let pairs: Vec<(Value, Value)> = (0..n as i64).map(|i| (key(i), Value::Int(i))).collect();
        let m = Map::from_distinct(pairs.clone());
        prop_assert_eq!(m.is_small(), n <= SMALL);
        prop_assert_eq!(m.len(), n);
        let got: Vec<(Value, Value)> = m.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        prop_assert_eq!(got, pairs);
    }
}

/// A map that keeps its key order through JSON (`{ORDERED [k v ...]}`, an
/// `fs` read with `"ordered" true`) comes back in that order (#494).
#[test]
fn ordered_json_maps_keep_their_order() {
    use gay_ys::value::{from_json, pr_str, to_json, ORDERED};
    let j = serde_json::json!({ ORDERED: ["z", 1, "a", { ORDERED: ["y", 2, "b", 3] }, "z", 4] });
    let v = from_json(&j);
    let Value::Map(m) = &v else { panic!("{v:?}") };
    let keys: Vec<String> = m.iter().map(|(k, _)| pr_str(k)).collect();
    assert_eq!(keys, ["\"z\"", "\"a\""]);
    assert_eq!(to_json(&v), serde_json::json!({"z": 4, "a": {"y": 2, "b": 3}}));
    // Anything else with that key is a plain map.
    assert!(matches!(&from_json(&serde_json::json!({ ORDERED: [1] })), Value::Map(m) if m.len() == 1));
}

/// Maps of flags that differ only in which flag is set hash apart (they
/// used to add up to the same number about half the time), and so do sets
/// of small numbers with the same sum.
#[test]
fn flags_set_differently_hash_apart() {
    use gay_ys::value::Value;
    use std::hash::{Hash, Hasher};
    let hash = |v: &Value| {
        let mut h = gay_ys::value::FxHasher::default();
        v.hash(&mut h);
        h.finish()
    };
    let names = ["a", "b", "c", "d", "door", "key", "lamp", "bridge"];
    let flags = |one: &str, other: &str| Value::map(Map::from_distinct(vec![(Value::str(one), Value::Int(1)), (Value::str(other), Value::Int(0))]));
    for (i, a) in names.iter().enumerate() {
        for b in &names[i + 1..] {
            assert_ne!(hash(&flags(a, b)), hash(&flags(b, a)), "{a} or {b} set");
        }
    }
    // A flag moved after the hash was cached takes the O(1) way.
    let mut m = Map::from_distinct(vec![(Value::str("door"), Value::Int(1)), (Value::str("key"), Value::Int(0))]);
    let before = m.structural_hash();
    m.insert(Value::str("door"), Value::Int(0));
    m.insert(Value::str("key"), Value::Int(1));
    assert_ne!(m.structural_hash(), before);
    assert_eq!(m.structural_hash(), Map::from_distinct(vec![(Value::str("door"), Value::Int(0)), (Value::str("key"), Value::Int(1))]).structural_hash());
}
