//! gay-server: runs a YS app (a folder with main.ys) that answers HTTP.
//! The guide is docs/server.md.
//!
//! The parts with no I/O are crates/gay-server-core (isolates, routes,
//! app.yaml, crypto), shared with the Workers target. Here:
//!
//! - [`server`]: worker threads, one isolate each, behind hyper; asks run
//!   on tokio; hot reload swaps in a new set of isolates.
//! - [`asks`], [`storage`], [`blobs`]: what the app asks for (fetch, sleep,
//!   SQLite, files).
//! - [`channels`]: pub/sub channels between requests.
//! - [`jobs`]: background jobs, kept in the app's database.
//! - [`wasm`]: the app's own WebAssembly plugins, on wasmtime.
//! - [`testrun`]: `gay-server test`, requests with scripted answers.
//! - [`workers`]: `gay-server build --target workers`.
//! - [`export`]: `gay-server export`, the app as a static site.
//! - [`folder`]: `gay-server static`, a folder's files with no app.
//! - [`cli`]: the commands, for `gay-server` and `gay server`.
//! - [`lint`]: `gay-server lint`, the engine's lint with the server prelude.

pub use gay_server_core::{auth, config, crypto, extend, http, isolate, load, request, router, secrets};

pub mod actors;
pub mod asks;
pub mod blobs;
pub mod bundle;
pub mod channels;
pub mod cli;
mod download;
pub mod export;
mod first_bytes;
pub mod folder;
pub mod jobs;
pub mod lint;
pub mod log;
pub mod metrics;
mod plugin_file;
pub mod server;
pub mod sources;
pub mod storage;
pub mod testrun;
pub mod tls;
pub mod wasm;
pub mod workers;
mod write_stall;
#[cfg(feature = "webtransport")]
pub mod wt;
