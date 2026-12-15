//! `cfg(server_core)`: crates/gay/src/http.rs (included here and in the engine) leaves
//! out its picture tests, since the server decodes no pictures.
fn main() {
    println!("cargo::rustc-check-cfg=cfg(server_core)");
    println!("cargo::rustc-cfg=server_core");
}
