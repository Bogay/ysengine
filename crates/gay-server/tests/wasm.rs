//! An app's own WebAssembly plugins (docs/server.md, "WebAssembly plugins"):
//! the same answers as wasmi gives a game, and nothing a module does holds
//! up or takes down the server.

use gay_server::isolate::{App, Isolate, Step};
use gay_server::server::{start, Options, Running};
use gay_server::wasm::read_app;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[global_allocator]
static GLOBAL: gay_ys::mem::Counting<std::alloc::System> = gay_ys::mem::Counting(std::alloc::System);

const MOD: &str = r#"(module
  (memory (export "memory") 1)
  (global $n (mut i32) (i32.const 0))
  (func (export "add") (param i32 i32) (result i32) (i32.add (local.get 0) (local.get 1)))
  (func (export "half") (param f64) (result f64) (f64.div (local.get 0) (f64.const 2)))
  (func (export "nan") (param f64) (result f64) (f64.div (local.get 0) (f64.const 0)))
  (func (export "div") (param i64 i64) (result i64) (i64.div_s (local.get 0) (local.get 1)))
  (func (export "spin") (param i32) (result i32) (loop $l (br $l)) (i32.const 0))
  (func $deep (export "deep") (param i32) (result i32) (i32.add (i32.const 1) (call $deep (local.get 0))))
  (func (export "grow") (param i32) (result i32) (memory.grow (local.get 0)))
  ;; Leaves the stack one place lower when it traps, as compiled code does.
  (func (export "trap") (result i32) (global.set $n (i32.add (global.get $n) (i32.const 1))) (unreachable))
  (func (export "count") (result i32) (global.set $n (i32.add (global.get $n) (i32.const 1))) (global.get $n)))"#;

/// An app with the plugin `m`, whose one route runs `body` with `req`.
fn app(name: &str, body: &str, yaml: &str, wat: &str) -> PathBuf {
    let dir = gay_test_tmp::dir().join(format!("gay-server-wasm-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("plugins/m")).unwrap();
    std::fs::write(dir.join("main.ys"), format!("!ys-0\ndefn home(req): json({body})\ndefn ok(req): text('ok')\nroutes =:: [[GET, /, home], [GET, /ok, ok]]\n")).unwrap();
    std::fs::write(dir.join("app.yaml"), format!("requires: [m]\n{yaml}")).unwrap();
    std::fs::write(dir.join("plugins/m/plugin.yaml"), "name: m\nkind: wasm\nfunctions:\n  add: {args: a b}\n  half: {args: x}\n  nan: {args: x}\n  div: {args: a b}\n  spin: {args: x}\n  deep: {args: x}\n  grow: {args: pages}\n  count: {}\n  trap: {}\n").unwrap();
    std::fs::write(dir.join("plugins/m/m.wasm"), wat::parse_str(wat).unwrap()).unwrap();
    dir
}

fn answer(app: &App) -> Result<Value, String> {
    let mut iso = Isolate::load(app)?;
    let Value::Object(req) = json!({"method": "GET", "path": "/", "headers": {}, "query": {}}) else { unreachable!() };
    match iso.begin(req as Map<String, Value>)? {
        Step::Reply(r) => Ok(r.data["json"].clone()),
        _ => Err("not a reply".into()),
    }
}

fn serve(dir: &Path, dev: bool) -> Running {
    start(dir, Options { port: Some(0), isolates: Some(1), quiet: true, dev, ..Options::default() }).unwrap()
}

fn get(s: &Running, path: &str) -> String {
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
    agent.get(format!("http://{}{path}", s.addr)).call().unwrap().body_mut().read_to_string().unwrap()
}

/// workers/e2e-app's module is its text, assembled; `GAY_WRITE=1` writes it.
#[test]
fn the_e2e_apps_module_is_its_text() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("workers/e2e-app/plugins");
    let wasm = wat::parse_file(dir.join("nums/nums.wat")).unwrap();
    for f in ["nums/nums.wasm", "nums-game/nums-game.wasm"] {
        if std::env::var_os("GAY_WRITE").is_some() {
            std::fs::write(dir.join(f), &wasm).unwrap();
        }
        assert!(std::fs::read(dir.join(f)).unwrap() == wasm, "{f} isn't nums.wat assembled: run this test with GAY_WRITE=1");
    }
}

/// Two plugins with one public name: the app doesn't start, as a game doesn't.
#[test]
fn two_plugins_with_the_same_function_stop_the_app() {
    let dir = app("clash", "m-add(1 2)", "", MOD);
    std::fs::write(dir.join("app.yaml"), "requires: [m, session]\n").unwrap();
    assert!(Isolate::load(&read_app(&dir).unwrap()).is_ok());
    // `m` with an `a-b` and `m-a` with a `b`: both are called m-a-b.
    let wasm = wat::parse_str(r#"(module (memory (export "memory") 1) (func (export "a-b") (result i32) (i32.const 1)) (func (export "b") (result i32) (i32.const 1)))"#).unwrap();
    for (name, function) in [("m", "a-b"), ("m-a", "b")] {
        std::fs::create_dir_all(dir.join("plugins").join(name)).unwrap();
        std::fs::write(dir.join(format!("plugins/{name}/plugin.yaml")), format!("name: {name}\nkind: wasm\nfunctions: [{function}]\n")).unwrap();
        std::fs::write(dir.join(format!("plugins/{name}/{name}.wasm")), &wasm).unwrap();
    }
    std::fs::write(dir.join("app.yaml"), "requires: [m, m-a]\n").unwrap();
    let e = Isolate::load(&read_app(&dir).unwrap()).err().unwrap_or_default();
    assert!(e.contains("both define m-a-b"), "{e}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A module that stopped halfway isn't used again: its stack is where the
/// trap left it.
#[test]
fn a_call_after_a_trap_gets_a_fresh_module() {
    for (name, yaml) in [("fresh", ""), ("fresh-wasmi", "same-as-game: [m]\n")] {
        let dir = app(name, "do(try(m-trap() catch(Throwable e nil)) try(m-trap() catch(Throwable e nil)) m-count())", yaml, MOD);
        assert_eq!(answer(&read_app(&dir).unwrap()).unwrap(), json!(1));
    }
}

/// A function given files runs beside the requests and stops at the
/// deadline, and gay-server test --db runs it too.
#[test]
fn a_function_given_files() {
    let wat = r#"(module (memory (export "memory") 1)
      (data (i32.const 0) "\07\02\00\00\00\05\04\00\00\00busy\05\05\00\00\00first")
      (func (export "gay_exports") (result i64) (i64.const 24))
      (func (export "gay_alloc") (param i32) (result i32) (i32.const 1025))
      (func (export "gay_call") (param $f i32) (param i32 i32) (result i64)
        (if (i32.eqz (local.get $f)) (then (loop $l (br $l))))
        (i64.or (i64.const 0x40500000000) (i64.extend_i32_u (i32.add (i32.load (i32.const 1031)) (i32.const 6))))))"#;
    let dir = app("files", "nil", "limits: {deadline-ms: 700}\n", wat);
    std::fs::write(dir.join("plugins/m/plugin.yaml"), "name: m\nkind: wasm\nfunctions: [busy, first]\n").unwrap();
    let main = "!ys-0\ndefn ok(req): text('ok')\ndefn put(req): ask(blob-put-text('a' 'abc') json)\ndefn first(req): ask(plugin-file('m-first' 'a' 'b') json)\ndefn busy(req): ask(plugin-file('m-busy' 'a' 'b') json)\ndefn b(req): blob-reply('b')\nroutes =:: [[GET, /ok, ok], [GET, /put, put], [GET, /first, first], [GET, /busy, busy], [GET, /b, b]]\n";
    std::fs::write(dir.join("main.ys"), main).unwrap();
    let s = serve(&dir, false);
    get(&s, "/put");
    assert!(get(&s, "/first").contains("\"size\":3"));
    assert_eq!(get(&s, "/b"), "abc");
    // Every place there is for such a call.
    let cores = std::thread::available_parallelism().unwrap().get();
    std::thread::scope(|t| {
        let busy: Vec<_> = (0..cores).map(|_| t.spawn(|| get(&s, "/busy"))).collect();
        std::thread::sleep(Duration::from_millis(100));
        // Its one isolate answers others meanwhile.
        let now = Instant::now();
        assert_eq!(get(&s, "/ok"), "ok");
        assert!(now.elapsed() < Duration::from_millis(500));
        for b in busy {
            let _ = b.join().unwrap();
        }
    });
    // The loops ended: a call gets a place again.
    std::thread::sleep(Duration::from_millis(100));
    assert!(get(&s, "/first").contains("\"size\":3"));
    std::fs::create_dir_all(dir.join("test")).unwrap();
    std::fs::write(dir.join("test/a.yaml"), "- {name: put, request: {path: /put}, reply: {status: 200}}\n- {name: first, request: {path: /first}, reply: {status: 200, json: {ok: true, key: b, size: 3, sha256: ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad}}}\n").unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_gay-server")).arg("test").arg(&dir).arg("--db").output().unwrap();
    assert!(out.status.success(), "{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
}

/// A real module (numbers and data) on both runtimes, and what a wrong call says.
#[test]
fn answers_are_the_ones_a_game_gets() {
    let dir = app("same", "vector(terra-fbm(1.25 7.5 5) terra-hull([{'x' 0 'y' 0} {'x' 4 'y' 0} {'x' 1 'y' 1} {'x' 0 'y' 4}]) str(m-nan(0.0)) m-half(3) m-add(2 3))", "", MOD);
    let terra = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/games/terrace/plugins/terra");
    std::fs::create_dir_all(dir.join("plugins/terra")).unwrap();
    for f in ["plugin.yaml", "terra.wasm"] {
        std::fs::copy(terra.join(f), dir.join("plugins/terra").join(f)).unwrap();
    }
    std::fs::write(dir.join("app.yaml"), "requires: [m, terra, template]\n").unwrap();
    let fast = read_app(&dir).unwrap();
    assert!(fast.plugins.iter().all(|p| p.runtime.is_some()));
    std::fs::write(dir.join("app.yaml"), "requires: [m, terra, template]\nsame-as-game: [m, terra]\n").unwrap();
    let slow = read_app(&dir).unwrap();
    assert!(slow.plugins.iter().all(|p| p.runtime.is_none()));
    let a = answer(&fast).unwrap();
    assert_eq!(a, answer(&slow).unwrap());
    assert_eq!((&a[1].as_array().unwrap().len(), &a[3], &a[4]), (&3, &json!(1.5), &json!(5)), "{a}");
}

#[test]
fn what_goes_wrong_in_a_module_is_an_error_in_the_app() {
    let err = |name: &str, body: &str, yaml: &str| answer(&read_app(&app(name, body, yaml, MOD)).unwrap()).unwrap_err();
    for yaml in ["", "same-as-game: [m]\n"] {
        let n = |s: &str| format!("{s}{}", yaml.len());
        assert!(err(&n("args"), "m-add(1)", yaml).contains("plugin m: wants 2 arguments, got 1"));
        assert!(err(&n("int"), "m-add(1 2.5)", yaml).contains("plugin m: wants an int, got a "));
        assert!(err(&n("zero"), "m-div(1 0)", yaml).contains("plugin m: "));
        assert!(err(&n("deep"), "m-deep(1)", yaml).contains("plugin m: "));
        // It stops by cpu-ms, as a loop in YS does.
        let t = Instant::now();
        let e = err(&n("spin"), "m-spin(1)", yaml);
        assert!(e.contains("stopped after 100 ms") && t.elapsed() < Duration::from_secs(5), "{e}");
        // 64 MB at most: more isn't given.
        let a = answer(&read_app(&app(&n("grow"), "vector(m-grow(1000) m-grow(100))", yaml, MOD)).unwrap()).unwrap();
        assert_eq!(a, json!([1, -1]));
    }
}

#[test]
fn a_server_goes_on_after_a_module_that_hangs() {
    let dir = app("serve", "m-spin(1)", "", MOD);
    let s = serve(&dir, true);
    for _ in 0..3 {
        assert!(get(&s, "/").contains("stopped after 100 ms"));
        assert_eq!(get(&s, "/ok"), "ok");
    }
    // A new module in dev is loaded as a new main.ys is.
    std::fs::write(dir.join("plugins/m/m.wasm"), wat::parse_str(MOD.replace("(loop $l (br $l)) (i32.const 0)", "(i32.const 42)")).unwrap()).unwrap();
    let t = Instant::now();
    while get(&s, "/") != "42" {
        assert!(t.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn what_doesnt_load_says_why() {
    let load = |name: &str, yaml: &str, wat: &str| read_app(&app(name, "1", yaml, wat)).and_then(|a| answer(&a)).unwrap_err();
    let e = load("import", "", r#"(module (import "env" "now" (func (result i32))) (memory (export "memory") 1))"#);
    assert_eq!(e, "m.wasm imports env::now, but a plugin may import nothing");
    let e = load("missing", "", r#"(module (memory (export "memory") 1))"#);
    assert!(e.contains("has no function add of numbers"), "{e}");
    let e = load("start", "", r#"(module (memory (export "memory") 1) (func $s (loop $l (br $l))) (start $s))"#);
    assert!(e.contains("its start took more than 2 s"), "{e}");
    let e = load("name", "same-as-game: [other]\n", MOD);
    assert!(e.contains("same-as-game names \"other\""), "{e}");
    let dir = app("kind", "1", "", MOD);
    std::fs::write(dir.join("plugins/m/plugin.yaml"), "name: m\n").unwrap();
    assert!(read_app(&dir).unwrap_err().contains("kind: wasm"));
    std::fs::write(dir.join("app.yaml"), "requires: [html]\n").unwrap();
    std::fs::create_dir_all(dir.join("plugins/html")).unwrap();
    std::fs::write(dir.join("plugins/html/plugin.yaml"), "name: html\n").unwrap();
    assert!(read_app(&dir).unwrap_err().contains("built-in plugin html"));
}

/// What `build --target workers` writes for a plugin (workers/e2e.mjs runs it).
#[test]
fn a_worker_gets_the_modules_as_files() {
    let dir = app("workers", "1", "", MOD);
    let (dist, worker) = (dir.join("dist"), dir.join("worker.wasm"));
    std::fs::write(&worker, "").unwrap();
    gay_server::workers::build(&dir, &dist, gay_server::workers::Wasm::File(worker), &[]).unwrap();
    let text = |f: &str| std::fs::read_to_string(dist.join(f)).unwrap();
    assert!(text("plugins.js").ends_with("import m0 from './plugin-m.wasm';\nexport default [m0];\n"), "{}", text("plugins.js"));
    assert!(text("app.js").contains(r#"{"in":["i32","i32"],"name":"add","out":"i32"}"#) || text("app.js").contains(r#"{"name":"add","in":["i32","i32"],"out":"i32"}"#));
    // The module says itself how much memory it may have, whatever it said before.
    let engine = wasmtime::Engine::default();
    for (declared, max) in [("1", 1024), ("1 5000", 1024), ("1 7", 7)] {
        let wat = MOD.replace("(export \"memory\") 1)", &format!("(export \"memory\") {declared})"));
        std::fs::write(dir.join("plugins/m/m.wasm"), wat::parse_str(wat).unwrap()).unwrap();
        let (_, module) = gay_server::wasm::for_workers(&read_app(&dir).unwrap().plugins[0]).unwrap();
        let module = wasmtime::Module::new(&engine, module).unwrap();
        let Some(wasmtime::ExternType::Memory(m)) = module.get_export("memory") else { panic!("no memory") };
        assert_eq!((m.minimum(), m.maximum()), (1, Some(max)));
    }
}

#[test]
fn lint_and_tests_know_the_plugin() {
    let dir = app("lint", "vector(m-add(1 2) m-add(1) m-nope(1))", "", MOD);
    let p = gay_server::lint::check(&dir, &gay_server::lint::parse(&[dir.display().to_string()]).unwrap().1).unwrap();
    let msgs: Vec<&str> = p.iter().filter_map(|p| p["msg"].as_str()).collect();
    assert!(msgs.len() == 2 && msgs.iter().any(|m| m.contains("m-nope")), "{msgs:?}");
    // A function that counts its calls would answer by which isolate it is in.
    let dir = app("twice", "m-count()", "", MOD);
    std::fs::create_dir_all(dir.join("test")).unwrap();
    std::fs::write(dir.join("test/a.yaml"), "- {name: a, request: {path: /}, reply: {status: 200}}\n").unwrap();
    let o = gay_server::testrun::run(&dir, None, false).unwrap();
    assert!(o.failed.len() == 1, "{:?}", o.failed);
}

/// ysc stops a recursion that goes too deep; a module called just before that
/// still has room for a recursion of its own.
#[test]
fn a_module_called_from_deep_in_ys_has_a_stack() {
    let dir = app("stack", "mapv(why range(0 4000 100))", "limits: {cpu-ms: 60000}\n", MOD);
    let main = std::fs::read_to_string(dir.join("main.ys")).unwrap();
    let why = "!ys-0\ndefn down(n): if((n == 0) m-deep(1) (1 + down((n - 1))))\ndefn why(n): try(down(n) catch(Throwable e str(e)))\n";
    std::fs::write(dir.join("main.ys"), main.replacen("!ys-0\n", why, 1)).unwrap();
    let s = serve(&dir, true);
    let said = get(&s, "/");
    assert!(said.contains("call stack exhausted") && said.contains("nested too deeply"), "{said}");
    assert_eq!(get(&s, "/ok"), "ok");
}
