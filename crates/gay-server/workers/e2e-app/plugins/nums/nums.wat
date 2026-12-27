;; What a plugin can do and do wrong, for e2e.mjs. nums.wasm is this file
;; assembled, and plugins/nums-game has the same module
;; (crates/gay-server/tests/wasm.rs checks both and says how to make them).
(module
  (memory (export "memory") 1)
  (global $n (mut i32) (i32.const 0))
  ;; Names for gay_exports: ["echo" "fail" "lost" "first" "size"].
  (data (i32.const 0) "\07\05\00\00\00\05\04\00\00\00echo\05\04\00\00\00fail\05\04\00\00\00lost\05\05\00\00\00first\05\04\00\00\00size")
  ;; The answer of fail: an error, "no such thing".
  (data (i32.const 64) "\01\05\0d\00\00\00no such thing")
  (func (export "add") (param i32 i32) (result i32) (i32.add (local.get 0) (local.get 1)))
  (func (export "add_long") (param i64 i64) (result i64) (i64.add (local.get 0) (local.get 1)))
  (func (export "third") (param f64) (result f64) (f64.div (local.get 0) (f64.const 3)))
  (func (export "third_short") (param f32) (result f32) (f32.div (local.get 0) (f32.const 3)))
  (func (export "div") (param i64 i64) (result i64) (i64.div_s (local.get 0) (local.get 1)))
  (func $deep (export "deep") (param i32) (result i32) (i32.add (i32.const 1) (call $deep (local.get 0))))
  (func (export "grow") (param i32) (result i32) (memory.grow (local.get 0)))
  ;; Counts the calls of this instance; `trap` traps after counting.
  (func $count (export "count") (result i32) (global.set $n (i32.add (global.get $n) (i32.const 1))) (global.get $n))
  (func (export "trap") (result i32) (drop (call $count)) (unreachable))
  ;; The arguments always go to the same place, with a byte in front of them.
  (func (export "gay_alloc") (param i32) (result i32) (i32.const 1025))
  (func (export "gay_exports") (result i64) (i64.const 51))
  (func (export "gay_call") (param $f i32) (param $ptr i32) (param $len i32) (result i64)
    ;; echo: "fine", and the arguments as they came.
    (if (i32.eqz (local.get $f)) (then
      (i32.store8 (i32.const 1024) (i32.const 0))
      (return (i64.or (i64.const 0x40000000000) (i64.extend_i32_u (i32.add (local.get $len) (i32.const 1)))))))
    (if (i32.eq (local.get $f) (i32.const 1)) (then (return (i64.const 0x4000000013))))
    ;; first: its first argument, a file, as it came. The byte before it is
    ;; the top one of how many arguments there are, a 0 as an answer's is.
    (if (i32.eq (local.get $f) (i32.const 3)) (then
      (return (i64.or (i64.const 0x40500000000) (i64.extend_i32_u (i32.add (i32.load (i32.const 1031)) (i32.const 6)))))))
    ;; size: how long that file is (an int: tag 3).
    (if (i32.eq (local.get $f) (i32.const 4)) (then
      (i32.store16 (i32.const 1000) (i32.const 0x0300))
      (i64.store (i32.const 1002) (i64.load32_u (i32.const 1031)))
      (return (i64.const 0x3e80000000a))))
    ;; lost: an answer past the end of the memory.
    (i64.const 0x7fffffff00000010)))
