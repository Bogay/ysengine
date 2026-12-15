//! The engine's shared state that threads touch, included from src/ with
//! `#[path]`, so loom can run it with its own `Arc` and `Mutex` and try
//! every interleaving (`just loom`). Without `--cfg loom` it builds
//! on std and the tests run once each, as plain tests.

#[path = "../../../src/network/slots.rs"]
pub mod slots;
