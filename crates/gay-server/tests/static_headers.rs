//! app.yaml `static-headers` (#684): sent with each static file by
//! gay-server, and written to public/_headers by `gay-server build --target
//! workers` (with `static-cache`, before the folder's own `_headers`).
use gay_server::isolate::App;
use gay_server::workers::{build, Wasm};
use std::path::PathBuf;

// As gay-server's main.rs: counts allocations for limits.memory-mb.
#[global_allocator]
static GLOBAL: gay_ys::mem::Counting<std::alloc::System> = gay_ys::mem::Counting(std::alloc::System);

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("gay-static-headers-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

fn app(name: &str, own_headers: bool) -> PathBuf {
    let d = tmp(name);
    std::fs::create_dir_all(d.join("public/tiles")).unwrap();
    std::fs::write(d.join("main.ys"), "!ys-0\nroutes =::\n- [GET, /api, api]\ndefn api(req): json({})\n").unwrap();
    std::fs::write(
        d.join("app.yaml"),
        "static: public\nstatic-cache: public, max-age=60\nstatic-headers:\n  access-control-allow-origin: '*'\n",
    )
    .unwrap();
    std::fs::write(d.join("public/tiles/1.png"), [0x89, b'P', b'N', b'G']).unwrap();
    if own_headers {
        std::fs::write(d.join("public/_headers"), "/tiles/*\n  x-tile: yes\n").unwrap();
    }
    d
}

#[test]
fn served_with_each_file() {
    let a = App::read(&app("serve", false)).unwrap();
    let r = a.statics.serve("GET", "/tiles/1.png", &[]).unwrap();
    assert!(r.headers.iter().any(|(k, v)| k == "access-control-allow-origin" && v == "*"), "{:?}", r.headers);
    assert!(r.headers.iter().any(|(k, v)| k == "cache-control" && v == "public, max-age=60"));
}

#[test]
fn workers_headers_file() {
    let wasm = tmp("wasm.wasm");
    std::fs::write(&wasm, b"\0asm").unwrap();
    for own in [false, true] {
        let dir = app(&format!("build-{own}"), own);
        let out = dir.join("out");
        build(&dir, &out, Wasm::File(wasm.clone()), &[]).unwrap();
        let h = std::fs::read_to_string(out.join("public/_headers")).unwrap();
        assert!(h.contains("/*\n  cache-control: public, max-age=60\n  access-control-allow-origin: *\n"), "{h}");
        assert_eq!(h.contains("/tiles/*\n  x-tile: yes"), own, "{h}");
        assert!(out.join("public/tiles/1.png").is_file());
    }
}
