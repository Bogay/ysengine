//! Time `compile` over YS files: `cargo run --release --example bench -- FILE...`.

fn main() {
    let srcs: Vec<String> = std::env::args().skip(1).map(|f| std::fs::read_to_string(f).unwrap()).collect();
    let bytes: usize = srcs.iter().map(String::len).sum();
    let t = std::time::Instant::now();
    for s in &srcs {
        let _ = gay_ys_front::compile(s);
    }
    let read = std::time::Instant::now();
    for s in &srcs {
        let _ = gay_ys_front::read(s);
    }
    println!(
        "{} files, {} KB: compile {:?}, read alone {:?}",
        srcs.len(),
        bytes / 1024,
        t.elapsed() - read.elapsed(),
        read.elapsed()
    );
}
