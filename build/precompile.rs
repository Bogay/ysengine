//! The prelude compiled ahead of time (gay-ys-front's `precompiled`): the
//! two sources the engine compiles it as, `!ys-0\n{prelude}=>: nil\n` (the
//! load, crates/gay/src/game/ and web/engine.js) and `!ys-0\n{prelude}` (the lint's
//! `prelude.ys`, crates/gay-ys-host/src/code.rs), as `prelude_load.pre` and
//! `prelude_lint.pre` in OUT_DIR. Each load, hot reload and lint then skips
//! the ~0.3 s (desktop) / ~0.4 s (browser) compile.
//!
//! With `on` false (crates/game-core, which only checks that the core
//! builds) both files are empty and nothing is registered.

use std::{env, fs, path::Path};

pub fn write(prelude: &str, on: bool) {
    let out = env::var("OUT_DIR").unwrap();
    for (name, src) in [("prelude_load.pre", load_source(prelude)), ("prelude_lint.pre", lint_source(prelude))] {
        let bytes = if on {
            let blocks = gay_ys_front::compile_blocks_mapped(&src).unwrap_or_else(|e| panic!("compiling the prelude: {e:?}"));
            gay_ys_front::precompiled::encode(&src, &blocks)
        } else {
            Vec::new()
        };
        fs::write(Path::new(&out).join(name), bytes).unwrap();
    }
}

pub fn load_source(prelude: &str) -> String {
    format!("!ys-0\n{prelude}=>: nil\n")
}

pub fn lint_source(prelude: &str) -> String {
    format!("!ys-0\n{prelude}")
}
