//! WebAssembly plugin functions, with test modules written in WAT.

use gay_ys::value::Value;

/// A module that has every kind of function the loader knows.
const TEST: &str = r#"
(module
  (memory (export "memory") 1)
  (global $top (mut i32) (i32.const 4096))
  (global $count (mut i64) (i64.const 0))
  ;; gay_exports' answer: ["echo" "fail" "junk"], 32 bytes at 0.
  (data (i32.const 0) "\07\03\00\00\00" "\05\04\00\00\00echo" "\05\04\00\00\00fail" "\05\04\00\00\00junk")
  ;; An error answer "boom", 10 bytes at 64.
  (data (i32.const 64) "\01\05\04\00\00\00boom")
  ;; Bump allocator; one byte more in front, a 0 for echo's answer.
  (func (export "gay_alloc") (param $n i32) (result i32)
    (local $p i32)
    (local.set $p (global.get $top))
    (i32.store8 (local.get $p) (i32.const 0))
    (global.set $top (i32.add (global.get $top) (i32.add (local.get $n) (i32.const 1))))
    (i32.add (local.get $p) (i32.const 1)))
  (func (export "gay_exports") (result i64) (i64.const 32))
  (func (export "gay_call") (param $i i32) (param $p i32) (param $n i32) (result i64)
    (if (i32.eq (local.get $i) (i32.const 0))
      (then (return (i64.or
        (i64.shl (i64.extend_i32_u (i32.sub (local.get $p) (i32.const 1))) (i64.const 32))
        (i64.extend_i32_u (i32.add (local.get $n) (i32.const 1)))))))
    (if (i32.eq (local.get $i) (i32.const 1))
      (then (return (i64.or (i64.shl (i64.const 64) (i64.const 32)) (i64.const 10)))))
    (i64.or (i64.shl (i64.const 64) (i64.const 32)) (i64.const 3)))
  (func (export "add") (param f64 f64) (result f64) (f64.add (local.get 0) (local.get 1)))
  (func (export "addi") (param i32 i64) (result i64) (i64.add (i64.extend_i32_s (local.get 0)) (local.get 1)))
  (func (export "half") (param f32) (result f32) (f32.mul (local.get 0) (f32.const 0.5)))
  ;; 0 + 1 + ... + n-1: many slices of fuel for a big n.
  (func (export "sum") (param $n i64) (result i64)
    (local $i i64) (local $s i64)
    (block $done (loop $l
      (br_if $done (i64.ge_s (local.get $i) (local.get $n)))
      (local.set $s (i64.add (local.get $s) (local.get $i)))
      (local.set $i (i64.add (local.get $i) (i64.const 1)))
      (br $l)))
    (local.get $s))
  (func (export "spin") (result i32) (loop $l (br $l)) (i32.const 0))
  (func (export "count") (result i64)
    (global.set $count (i64.add (global.get $count) (i64.const 1)))
    (global.get $count))
  ;; Pages it could grow to, one at a time.
  (func (export "grow") (result i32)
    (block $done (loop $l
      (br_if $done (i32.eq (memory.grow (i32.const 1)) (i32.const -1)))
      (br $l)))
    (memory.size))
  (func (export "trap") (result i32) unreachable)
)
"#;

const FNS: &[&str] = &["echo", "fail", "junk", "add", "addi", "half", "sum", "spin", "count", "grow", "trap"];

fn rt() -> gay_ys::Runtime {
    let mut rt = gay_ys::Runtime::new();
    let wasm = wat::parse_str(TEST).unwrap();
    gay_wasm::install(&mut rt, &gay_wasm::engine(), "t", &wasm, FNS, None).unwrap();
    rt
}

fn run(rt: &mut gay_ys::Runtime, code: &str) -> Result<Value, String> {
    rt.load(code).map_err(|e| e.to_string())
}

#[test]
fn numbers_go_straight() {
    let mut rt = rt();
    assert_eq!(run(&mut rt, "(t-add 1 2.5)"), Ok(Value::Float(3.5)));
    assert_eq!(run(&mut rt, "(t-addi -2 9007199254740993)"), Ok(Value::Int(9007199254740991)), "i64 exact");
    assert_eq!(run(&mut rt, "(t-half 3)"), Ok(Value::Float(1.5)));
    assert!(run(&mut rt, "(t-addi 1.5 1)").unwrap_err().contains("wants an int"));
    assert!(run(&mut rt, "(t-addi 4294967296 1)").unwrap_err().contains("doesn't fit"));
    assert!(run(&mut rt, "(t-add 1)").unwrap_err().contains("wants 2 arguments"));
    assert!(run(&mut rt, "(t-add \"1\" 2)").unwrap_err().contains("wants a number"));
}

#[test]
fn data_goes_as_bytes() {
    let mut rt = rt();
    let want = run(&mut rt, r#"[{:a [1 2.5] "b" nil} :k "s" true]"#).unwrap();
    assert_eq!(run(&mut rt, r#"(t-echo {:a [1 2.5] "b" nil} :k "s" true)"#), Ok(want));
    let e = run(&mut rt, "(t-fail 1)").unwrap_err();
    assert!(e.contains("plugin t: boom"), "{e}");
    let e = run(&mut rt, "(t-junk)").unwrap_err();
    assert!(e.contains("aren't an answer"), "{e}");
    let e = run(&mut rt, "(t-echo inc)").unwrap_err();
    assert!(e.contains("can't take a function"), "{e}");
}

#[test]
fn long_calls_run_in_slices_and_stop_at_the_time_limit() {
    let mut rt = rt();
    // About 7 instructions a round: dozens of slices.
    let n: i64 = 10_000_000;
    let got = gay_ys::eval::with_time_limit(60_000.0, || run(&mut rt, &format!("(t-sum {n})")));
    assert_eq!(got, Ok(Value::Int(n * (n - 1) / 2)));
    let t = std::time::Instant::now();
    let e = gay_ys::eval::with_time_limit(200.0, || run(&mut rt, "(t-spin)")).unwrap_err();
    assert!(e.contains("stopped after 200 ms"), "{e}");
    assert!(t.elapsed().as_millis() < 2000, "stopped late: {:?}", t.elapsed());
    // The module still answers afterwards.
    assert_eq!(run(&mut rt, "(t-add 1 1)"), Ok(Value::Float(2.0)));
}

#[test]
fn memory_is_capped_and_traps_are_errors() {
    let mut rt = rt();
    let pages = (gay_wasm::MAX_MEMORY / 65536) as i64;
    assert_eq!(run(&mut rt, "(t-grow)"), Ok(Value::Int(pages)));
    let e = run(&mut rt, "(t-trap)").unwrap_err();
    assert!(e.contains("plugin t:"), "{e}");
}

#[test]
fn state_between_calls_shows_in_the_purity_check() {
    let mut rt = rt();
    let was = gay_guest::check_twice(true);
    assert_eq!(run(&mut rt, "(t-add 1 2)"), Ok(Value::Float(3.0)));
    assert_eq!(run(&mut rt, "(t-echo 1)"), Ok(Value::vec(vec![Value::Int(1)])));
    let e = run(&mut rt, "(t-count)").unwrap_err();
    assert!(e.contains("t-count gave 1 and then 2"), "{e}");
    gay_guest::check_twice(was);
}

#[test]
fn bad_modules_dont_load() {
    let engine = gay_wasm::engine();
    let load = |wat: &str, fns: &[&str]| gay_wasm::load(&engine, "p", &wat::parse_str(wat).unwrap(), fns).err().unwrap();
    let e = load(r#"(module (import "env" "now" (func)) (memory (export "memory") 1))"#, &[]);
    assert!(e.contains("imports env::now"), "{e}");
    let e = load("(module)", &[]);
    assert!(e.contains("no memory"), "{e}");
    let e = load(TEST, &["nope"]);
    assert!(e.contains("no function nope"), "{e}");
    let e = load(r#"(module (memory (export "memory") 1) (func (export "f") (param i32)))"#, &["f"]);
    assert!(e.contains("no function f of numbers"), "{e}");
    let e = load(r#"(module (memory (export "memory") 1) (func $s (loop $l (br $l))) (start $s))"#, &[]);
    assert!(e.contains("fuel"), "{e}");
    assert!(gay_wasm::load(&engine, "p", b"not wasm", &[]).err().unwrap().starts_with("p.wasm: "));
}

#[test]
fn hot_reload_keeps_the_names_a_game_holds() {
    let mut rt = gay_ys::Runtime::new();
    let engine = gay_wasm::engine();
    let v1 = wat::parse_str(r#"(module (memory (export "memory") 1) (func (export "v") (result i32) (i32.const 1)))"#).unwrap();
    let v2 = wat::parse_str(r#"(module (memory (export "memory") 1) (func (export "v") (result i32) (i32.const 2)))"#).unwrap();
    let slot = gay_wasm::install(&mut rt, &engine, "r", &v1, &["v"], None).unwrap();
    run(&mut rt, "(def held r-v)").unwrap();
    assert_eq!(run(&mut rt, "(held)"), Ok(Value::Int(1)));
    gay_wasm::install(&mut rt, &engine, "r", &v2, &["v"], Some(slot)).unwrap();
    assert_eq!(run(&mut rt, "(held)"), Ok(Value::Int(2)));
}

/// A huge table is refused like a huge memory, and so is growing one past
/// the cap (table.grow answers -1).
#[test]
fn tables_are_capped() {
    let e = gay_wasm::engine();
    let bomb = wat::parse_str(r#"(module (memory (export "memory") 1) (table 100000000 funcref) (func (export "one") (result i32) i32.const 1))"#).unwrap();
    assert!(gay_wasm::load(&e, "bomb", &bomb, &["one"]).is_err());
    let grow = wat::parse_str(r#"(module (memory (export "memory") 1) (table 1 funcref)
        (func (export "grow") (param i32) (result i32) ref.null func local.get 0 table.grow 0))"#).unwrap();
    let g = gay_wasm::load(&e, "grow", &grow, &["grow"]).unwrap();
    use gay_guest::Guest;
    assert_eq!(g.call(0, &[Value::Int(10)]).ok().unwrap(), Value::Int(1));
    assert_eq!(g.call(0, &[Value::Int(100_000_000)]).ok().unwrap(), Value::Int(-1));
}
