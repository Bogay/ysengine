//! The prelude for src/game/ (build/prelude.rs: crates/gay-core/prelude/*.ys
//! joined, its guides for `gay doc`, the built-in packages), compiled ahead
//! of time (build/precompile.rs), and the third-party notices src/fs_check.rs
//! embeds (build/notices.rs: notices.yaml, its section made again for an
//! app's own native plugins: the browser's when built for wasm32).

#[allow(dead_code, reason = "shared with gay's build script; this one only writes the YAML")]
#[path = "../../build/notices.rs"]
mod notices;
#[path = "../../build/precompile.rs"]
mod precompile;
#[path = "../../build/prelude.rs"]
mod prelude;

fn main() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    prelude::write(&root, true);
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    precompile::write(&std::fs::read_to_string(out.join("prelude.ys")).unwrap(), true);
    let web = std::env::var("CARGO_CFG_TARGET_ARCH").is_ok_and(|a| a == "wasm32");
    notices::write_yaml(&root, if web { notices::Section::Web } else { notices::Section::Native });
    // Embedded gzipped: 1.4 MB of licence texts, a tenth of it packed. The browser's module has to
    // stay under 25 MiB (scripts/wasm-sizes.txt).
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
    std::io::Write::write_all(&mut gz, &std::fs::read(out.join("notices.yaml")).unwrap()).unwrap();
    std::fs::write(out.join("notices.yaml.gz"), gz.finish().unwrap()).unwrap();
}
