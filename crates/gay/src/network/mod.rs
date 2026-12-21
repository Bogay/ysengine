//! Online play: netcode, the relay, its wire format, transports and sign-in tokens.
//!
//! The crate root re-exports net, wt and rollplay, so the rest of the engine names them
//! `crate::<module>`; token is named by its path.

pub(crate) mod net;
pub(crate) mod wt;
pub(crate) mod token;
pub(crate) mod rollplay;
