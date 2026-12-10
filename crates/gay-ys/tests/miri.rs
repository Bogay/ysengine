//! Small runs of the code around ysc's `unsafe` (the counting allocator,
//! src/mem.rs, and the VM's register stack, src/vm.rs) and the values they
//! hold, sized for Miri:
//! `cargo +nightly miri test -p gay-ys --test miri` (scripts/check.sh --full,
//! scripts/miri.sh) checks them for undefined behaviour. They pass as plain
//! tests too.

use gay_ys::{Runtime, value::Value};

#[global_allocator]
static GLOBAL: gay_ys::mem::Counting<std::alloc::System> = gay_ys::mem::Counting(std::alloc::System);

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
    let s: String = (0..300).map(|i| char::from(b'a' + (i % 26) as u8)).collect();
    assert_eq!(s.len(), 300);
    let b = Box::new([7u128; 4]);
    assert_eq!(b[3], 7);
    drop((v, z, s, b));
    // The count is the process's: other test threads allocate too, so only
    // check that it moves and stays sane.
    assert!(gay_ys::mem::live() < 1 << 40);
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
        assert_eq!(gay_ys::value::pr_str(&v), r#"[12 121 nil "é"]"#);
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

#[test]
fn the_vm_register_stack_holds() {
    // The register VM (src/vm.rs) keeps frames in windows on a raw-pointer
    // stack of segments. Deep enough calls to cross into a second segment
    // (4096 registers), an error thrown from deep inside (every window
    // cleared and popped as it unwinds), `try` run by the tree evaluator on
    // VM registers, closures, a loop with `recur`, and moved arguments.
    let big = std::thread::Builder::new().stack_size(256 << 20);
    big.spawn(|| {
        gay_ys::vm::set_enabled(true);
        let mut rt = Runtime::new();
        let v = rt
            .load(
                r#"(defn down [n acc] (if (< n 1) (count acc) (+ 1 (down (- n 1) (assoc acc :n n)))))
                   (defn boom [n] (if (< n 1) (throw (ex-info "deep" {})) (+ 1 (boom (- n 1)))))
                   (defn caught [] (try (boom 300) (catch Exception e (ex-message e))))
                   (defn adder [k] (fn [x] (+ x k)))
                   (defn sum [n] (loop [i 0 s 0.0] (if (< i n) (recur (+ i 1) (+ s 0.5)) s)))
                   [(down 700 {}) (caught) (down 50 {}) ((adder 3) 4) (sum 10)]"#,
            )
            .unwrap();
        gay_ys::vm::set_enabled(false);
        assert_eq!(gay_ys::value::pr_str(&v), r#"[701 "deep" 51 7 5.0]"#);
    })
    .unwrap()
    .join()
    .unwrap();
}
