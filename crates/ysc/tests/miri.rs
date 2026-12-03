//! Small runs of the code around ysc's one piece of `unsafe` (the counting
//! allocator, src/mem.rs) and the values it allocates, sized for Miri:
//! `cargo +nightly miri test -p ysc --test miri` (scripts/check.sh --full,
//! scripts/miri.sh) checks them for undefined behaviour. They pass as plain
//! tests too.

use ysc::{Runtime, value::Value};

#[global_allocator]
static GLOBAL: ysc::mem::Counting<std::alloc::System> = ysc::mem::Counting(std::alloc::System);

#[test]
fn the_counting_allocator_hands_out_and_takes_back() {
    // alloc, alloc_zeroed, realloc (grow and shrink) and dealloc, with
    // alignments the evaluator uses.
    let mut v: Vec<u64> = Vec::with_capacity(3);
    v.extend([1, 2, 3]);
    v.extend(0..200);
    v.shrink_to_fit();
    assert_eq!(v[0] + v[202], 200);
    let z = vec![0u8; 5000];
    assert!(z.iter().all(|b| *b == 0));
    let s: String = (0..300)
        .map(|i| char::from(b'a' + (i % 26) as u8))
        .collect();
    assert_eq!(s.len(), 300);
    let b = Box::new([7u128; 4]);
    assert_eq!(b[3], 7);
    drop((v, z, s, b));
    // The count is the process's: other test threads allocate too, so only
    // check that it moves and stays sane.
    assert!(ysc::mem::live() < 1 << 40);
}

#[test]
fn a_small_program_runs() {
    // Reading, macros, maps across the small/big switch and closures: the
    // values the runtime allocates, under Miri's eye.
    let big = std::thread::Builder::new().stack_size(64 << 20);
    big.spawn(|| {
        let mut rt = Runtime::new();
        let v = rt
            .load(
                r#"(defn f [n] (reduce (fn [m i] (assoc m i (* i i))) {} (range n)))
                   (let [m (f 12)] [(count m) (get m 11) (get (dissoc m 3) 3) "é"])"#,
            )
            .unwrap();
        assert_eq!(ysc::value::pr_str(&v), r#"[12 121 nil "é"]"#);
    })
    .unwrap()
    .join()
    .unwrap();
}

#[test]
fn values_drop_cleanly() {
    let mut rt = Runtime::new();
    let a = rt.load("(atom {:a [1 2 3]})").unwrap();
    let copy = a.clone();
    drop(rt);
    drop(a);
    // The atom outlives the runtime and the other handle to it.
    assert!(matches!(copy, Value::Atom(_)));
    drop(copy);
}
