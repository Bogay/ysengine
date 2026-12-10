//! Small and big vectors (the switch is at 32 items) behave as one type:
//! every operation across the limit, equal vectors as map keys and set
//! members whatever their form, and a change never shows in an old version.

use gay_ys::{Runtime, value::Value};

fn check(rt: &mut Runtime, src: &str) {
    assert_eq!(rt.load(src).unwrap(), Value::Bool(true), "{src}");
}

#[test]
fn vectors_are_the_same_across_the_small_limit() {
    let mut rt = Runtime::new();
    let rt = &mut rt;
    // Growing past 32 by conj, into, assoc at the end and vec.
    check(rt, "(= (reduce conj [] (range 40)) (vec (range 40)))");
    check(rt, "(= (count (reduce conj [] (range 33))) 33)");
    check(
        rt,
        "(= (into (vec (range 31)) [31 32 33]) (vec (range 34)))",
    );
    check(
        rt,
        "(= (assoc (vec (range 32)) 32 :x) (conj (vec (range 32)) :x))",
    );
    // Shrinking: subvec, pop, filter, empty.
    check(rt, "(= (subvec (vec (range 70)) 60 63) [60 61 62])");
    check(rt, "(= (pop (vec (range 33))) (vec (range 32)))");
    check(rt, "(= (filterv odd? (range 70)) (vec (range 1 70 2)))");
    check(rt, "(= (empty (vec (range 70))) [])");
    // Equal across forms: as keys, set members, hash, and with lists.
    check(
        rt,
        "(let [a (subvec (vec (range 70)) 2 5) b [2 3 4]]
           (and (= a b) (= (hash a) (hash b)) (= (get {a :v} b) :v) (contains? #{a} b)))",
    );
    check(
        rt,
        "(= (hash (pop (vec (range 33)))) (hash (vec (range 32))))",
    );
    check(rt, "(= (vec (range 60)) (apply list (range 60)))");
    // Old versions stay as they were.
    check(
        rt,
        "(let [a [1 2 3] b (assoc a 0 9) c (conj a 4) d (pop a)]
           (and (= a [1 2 3]) (= b [9 2 3]) (= c [1 2 3 4]) (= d [1 2])))",
    );
    check(
        rt,
        "(let [a (vec (range 32)) b (conj a 32) c (assoc b 0 :z) d (pop c)]
           (and (= a (vec (range 32))) (= (count b) 33) (= (nth b 0) 0)
                (= (nth c 0) :z) (= (nth d 0) :z) (= (count d) 32)))",
    );
    // seq, mapv, peek, reverse, update on both sides of the limit.
    check(
        rt,
        "(every? (fn [n]
                  (let [v (vec (range n))]
                    (and (= (seq v) (seq (range n)))
                         (= (count (mapv inc v)) n)
                         (= (peek v) (when (pos? n) (dec n)))
                         (= (vec (reverse (reverse v))) v)
                         (or (zero? n) (= (nth (update v 0 inc) 0) 1)))))
                (range 0 70))",
    );
}
