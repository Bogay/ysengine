//! Developer commands that need the binary's window or headless host: bench, movie, fuzz, mutate, send, the
//! in-window devtools and the editor's commands (`edit --cmd`).
//!
//! The crate root re-exports the modules defined here, so the rest of the engine names them
//! `crate::<module>`. The other developer commands are in crates/gay-devtools; the profilers are
//! in gay_core.

pub(crate) mod bench;
pub(crate) mod movie;
pub(crate) mod editcmd;
pub(crate) mod devtools;
pub(crate) mod fuzz;
pub(crate) mod mutate;
pub(crate) mod send;
pub(crate) mod webtest;
