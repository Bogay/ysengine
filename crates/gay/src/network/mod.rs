//! Online play: netcode, the relay, its wire format, transports and sign-in tokens.
//!
//! The crate root re-exports each module here, so the rest of the engine names them
//! `crate::<module>` as before, also those that now live in other crates.

pub(crate) mod net;
pub(crate) mod wt;
pub(crate) mod token;
pub(crate) mod rollplay;
