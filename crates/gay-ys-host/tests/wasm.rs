//! `kind: wasm` plugins in an Instance (#489): loading, hot reload in the
//! same place, names the game already has, and unloading.
#![cfg(feature = "wasm")]

use gay_ys_host::{Instance, WasmFunction};

fn module(k: i32) -> Vec<u8> {
    wat::parse_str(format!(r#"(module (memory (export "memory") 1) (func (export "get") (result i32) (i32.const {k})))"#)).unwrap()
}

fn get(name: &str) -> Vec<WasmFunction> {
    vec![WasmFunction { export: "get".into(), name: name.into(), ..Default::default() }]
}

#[test]
fn modules_load_reload_and_unload() {
    let mut ys = Instance::new();
    ys.load_wasm("k", &module(1), &get("k-get")).unwrap();
    ys.eval("!ys-0\ndefn held(): k-get()\n").unwrap();
    assert_eq!(ys.eval("!ys-0\n=>: held()\n").unwrap(), 1);
    ys.load_wasm("k", &module(2), &get("k-get")).unwrap();
    assert_eq!(ys.eval("!ys-0\n=>: held()\n").unwrap(), 2);
    ys.keep_wasm(&["other".into()]);
    let e = ys.eval("!ys-0\n=>: held()\n").unwrap_err().to_string();
    assert!(e.contains("unloaded"), "{e}");
}

#[test]
fn a_name_the_game_has_is_an_error() {
    let mut ys = Instance::new();
    let e = ys.load_wasm("map", &module(1), &get("mapv")).unwrap_err();
    assert!(e.contains("mapv has the name of a function"), "{e}");
    let e = ys.load_wasm("k", b"\0asm", &get("k-get")).unwrap_err();
    assert!(e.starts_with("k.wasm: "), "{e}");
}
