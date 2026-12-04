//! gay-server's core, with no I/O of its own: what both the native server
//! (crates/gay-server) and the Cloudflare Workers module
//! (crates/gay-server/workers/wasm) run.
//!
//! - [`isolate`]: one ysc runtime with the app loaded, and the request
//!   protocol (a reply, or an ask and its continuation).
//! - [`router`], [`config`], [`request`]: the route table, `app.yaml`, the
//!   request as data.
//! - [`crypto`]: the crypto asks, done without leaving the isolate's host.
//! - [`channels`]: the `channel` ask (pub/sub), checked; the native server
//!   keeps the channels.
//! - [`files`]: the app's `content:` and `static:` folders.

#[path = "../../../src/load.rs"]
pub mod load;
#[path = "../../../src/http.rs"]
#[allow(dead_code)]
pub mod http;
#[path = "../../../src/auth.rs"]
#[allow(dead_code)]
pub mod auth;
/// For the fetch ask's user agent (src/http.rs natively; the Workers module
/// hands it to worker.js).
pub mod version {
    pub const VERSION: &str = env!("CARGO_PKG_VERSION");
}

pub mod asks;
pub mod channels;
pub mod config;
pub mod crypto;
pub mod files;
pub mod isolate;
pub mod packages;
pub mod request;
pub mod router;
pub mod sql;
