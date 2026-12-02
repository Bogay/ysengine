//! gay-server: runs a YS app (a folder with main.ys) that answers HTTP.
//! The design is /mnt/project-files/ys-server/design.md; the guide is
//! docs/server.md.
//!
//! - [`isolate`]: one ysc runtime with the app loaded, and the request
//!   protocol (a reply, or an ask and its continuation).
//! - [`server`]: worker threads, one isolate each, behind hyper; asks run
//!   on tokio; hot reload swaps in a new set of isolates.
//! - [`testrun`]: `gay-server test`, requests with scripted answers.
//! - [`storage`], [`crypto`]: the `sql`, `kv` and crypto asks.
//! - [`router`], [`config`]: the route table and `app.yaml`, plain data.

#[path = "../../../src/load.rs"]
pub mod load;
#[path = "../../../src/http.rs"]
#[allow(dead_code)]
mod http;
#[path = "../../../src/auth.rs"]
#[allow(dead_code)]
mod auth;
/// For src/http.rs's user agent.
mod version {
    pub const VERSION: &str = env!("CARGO_PKG_VERSION");
}

pub mod asks;
pub mod config;
pub mod crypto;
pub mod isolate;
pub mod request;
pub mod router;
pub mod server;
pub mod storage;
pub mod testrun;
