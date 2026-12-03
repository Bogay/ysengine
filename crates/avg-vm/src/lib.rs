//! The AVG runtime core: IR types, the expression language and the VM.
//!
//! Shared by `avgc` (linker, verifier, headless runner) and `avg-player`
//! (the renderer), so the game runs exactly the code the verifier checks.

pub mod expr;
pub mod ir;
pub mod vm;
pub mod state;
