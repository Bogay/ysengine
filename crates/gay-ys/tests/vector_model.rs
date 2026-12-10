//! ysc's vector against a model: any run of pushes, pops, sets and slices,
//! across the switch from the small form (up to `SMALL` items) to the big
//! one and back down, gives the items, length, equality and hash a plain
//! `Vec` would, and the two forms of the same items are indistinguishable.

use proptest::prelude::*;
use std::hash::{Hash, Hasher};
use gay_ys::value::{FxHasher, Value, Vector};
use gay_ys::vector::SMALL;

#[derive(Debug, Clone)]
enum Op {
    Push(i64),
    Pop,
    Set(usize, i64),
    Slice(usize, usize),
    Append(Vec<i64>),
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        6 => any::<i64>().prop_map(Op::Push),
        2 => Just(Op::Pop),
        2 => (0..3 * SMALL, any::<i64>()).prop_map(|(i, x)| Op::Set(i, x)),
        1 => (0..3 * SMALL, 0..3 * SMALL).prop_map(|(a, b)| Op::Slice(a.min(b), a.max(b))),
        1 => prop::collection::vec(any::<i64>(), 0..SMALL + 4).prop_map(Op::Append),
    ]
}

fn ints(v: &[i64]) -> Vec<Value> {
    v.iter().map(|x| Value::Int(*x)).collect()
}

fn hash(v: &Value) -> u64 {
    let mut h = FxHasher::default();
    v.hash(&mut h);
    h.finish()
}

/// The same items in the big form, whatever their number.
fn big(items: &[Value]) -> Vector {
    Vector::Big(std::rc::Rc::new(items.iter().cloned().collect()))
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2000))]

    #[test]
    fn a_vector_acts_like_a_vec(ops in prop::collection::vec(op(), 0..80)) {
        let mut v = Vector::new();
        let mut model: Vec<i64> = Vec::new();
        for op in ops {
            // Keep the previous version: a change must not show in it.
            let before = v.clone();
            let before_items = model.clone();
            match op {
                Op::Push(x) => {
                    v.push_back(Value::Int(x));
                    model.push(x);
                }
                Op::Pop => {
                    prop_assert_eq!(v.pop_back(), model.pop().map(Value::Int));
                }
                Op::Set(i, x) => {
                    if i < model.len() {
                        let old = v.set(i, Value::Int(x));
                        prop_assert_eq!(old, Value::Int(std::mem::replace(&mut model[i], x)));
                    }
                }
                Op::Slice(a, b) => {
                    if b <= model.len() {
                        v = v.slice(a..b);
                        model = model[a..b].to_vec();
                    }
                }
                Op::Append(xs) => {
                    v.append(Vector::from_vec(ints(&xs)));
                    model.extend(xs);
                }
            }
            prop_assert_eq!(before.iter().cloned().collect::<Vec<_>>(), ints(&before_items));
            prop_assert_eq!(v.len(), model.len());
            let want = ints(&model);
            prop_assert_eq!(v.iter().cloned().collect::<Vec<_>>(), want.clone());
            prop_assert_eq!(v.clone().into_iter().collect::<Vec<_>>(), want.clone());
            prop_assert_eq!(v.last(), want.last());
            prop_assert_eq!(v.front(), want.first());
            if model.len() > SMALL {
                prop_assert!(matches!(v, Vector::Big(_)));
            }
            // Equal and the same hash in either form, and as a list.
            let (small, large) = (Value::vec(want.clone()), Value::Vec(big(&want)));
            prop_assert_eq!(Value::Vec(v.clone()), small.clone());
            prop_assert_eq!(&small, &large);
            prop_assert_eq!(hash(&small), hash(&large));
            prop_assert_eq!(hash(&Value::Vec(v.clone())), hash(&large));
            prop_assert_eq!(&large, &Value::list(want.clone()));
            prop_assert_eq!(hash(&large), hash(&Value::list(want)));
        }
    }

    #[test]
    fn from_vec_is_small_exactly_up_to_small(n in 0..(3 * SMALL)) {
        let items = ints(&(0..n as i64).collect::<Vec<_>>());
        let v = Vector::from_vec(items.clone());
        prop_assert_eq!(matches!(v, Vector::Small(_)), n <= SMALL);
        let c: Vector = items.iter().cloned().collect();
        prop_assert_eq!(matches!(c, Vector::Small(_)), n <= SMALL);
        prop_assert_eq!(v, c);
    }
}
