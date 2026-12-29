//! gay-server's core, with no I/O of its own: what both the native server
//! (crates/gay-server) and the Cloudflare Workers module
//! (crates/gay-server/workers/wasm) run.
//!
//! - [`isolate`]: one ysc runtime with the app loaded, and the request
//!   protocol (a reply, or an ask and its continuation).
//! - [`router`], [`config`], [`request`]: the route table, `app.yaml`, the
//!   request as data.
//! - [`crypto`]: the crypto asks, done without leaving the isolate's host.
//! - [`secrets`]: the handles an app holds for its secrets, filled where a key goes.
//! - [`presign`]: the `upload-url` ask, a signed URL to put a file in a bucket.
//! - [`channels`]: the `channel` ask (pub/sub), checked; the native server
//!   keeps the channels.
//! - [`files`]: the app's `content:` and `static:` folders.
//! - [`blobs`]: the `blob` ask, checked, and what a `blob-reply` sends.
//! - [`jobs`]: background jobs, the `job` ask and what a job's steps write.
//! - [`plugins`]: the app's own WebAssembly plugins.
//! - [`code`]: the app's code as the engine's lint, completion and
//!   go-to-definition see it (`gay-server lint`, `gay lsp`, the editor).

pub use gay_formats::dev_vars;
pub use gay_formats::load;
/// The fetch ask's checks and answers, as the engine's http effect has them
/// (crates/gay-http; natively it sends with ureq too). It decodes no
/// pictures: an `"as" "image"` fetch answers that it can't.
pub use gay_http as http;
pub use gay_formats::auth;
/// The engine's version and format checks: the fetch ask's user agent
/// (crates/gay-http/src/lib.rs natively; the Workers module hands it to worker.js), and a
/// package's `engine` for the `package-check` ask.
pub use gay_formats::version;
/// What the `package-check` ask needs to read a `.gay` as `gay pkg`
/// does: its archive, its manifest and its hash (crates/gay-formats/src/package.rs).
pub use gay_formats::load_archive;
pub use gay_formats::pack_exports;
pub use gay_formats::plugin_manifest;
pub use gay_formats::package;

pub mod asks;
pub mod blobs;
pub mod channels;
pub mod code;
pub mod config;
pub mod crypto;
pub mod extend;
pub mod files;
pub mod isolate;
pub mod jobs;
pub mod lag;
pub mod oidc;
pub mod packages;
pub mod creations;
pub mod gaypkg;
pub mod mail;
pub mod passkey;
pub mod password;
pub mod plugin_file;
pub mod plugins;
pub mod presign;
pub mod request;
pub mod actors;
pub mod router;
pub mod rs256;
pub mod script;
pub mod secrets;
pub mod script_test;
pub mod sql;
