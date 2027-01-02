//! gay-server: run a YS app that answers HTTP (docs/server.md). The commands are
//! src/cli.rs, which `gay server` runs too; this program is the small one for a server,
//! without the engine's window, GPU and sound.

// Counts allocations for each isolate's memory limit (app.yaml limits.memory-mb).
#[global_allocator]
static GLOBAL: gay_ys::mem::Counting<std::alloc::System> = gay_ys::mem::Counting(std::alloc::System);

fn main() {
    gay_server::cli::program(&std::env::args().skip(1).collect::<Vec<_>>());
}
