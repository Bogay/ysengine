//! Online play: netcode, the relay, its wire format, transports and sign-in tokens.
//!
//! The crate root re-exports each module here, so the rest of the engine names them
//! `crate::<module>` as before; other crates include some of these files with `#[path]`.

pub(crate) mod net;
pub(crate) mod netcode;
pub(crate) mod relay;
pub(crate) mod wire;
pub(crate) mod wt;
pub(crate) mod rollplay;
pub(crate) mod slots;
pub(crate) mod auth;
