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
//! - [`blobs`]: the `blob` ask, checked, and what a `blob-reply` sends.
//! - [`code`]: the app's code as the engine's lint, completion and
//!   go-to-definition see it (`gay-server lint`, `gay lsp`, the editor).

#[path = "../../../src/data/load.rs"]
pub mod load;
#[path = "../../../src/http.rs"]
#[allow(dead_code)]
pub mod http;
/// What src/http.rs needs of src/data/load_media.rs: the server decodes no
/// pictures, so an `"as" "image"` fetch answers that it can't.
pub mod load_media {
    use crate::load::{Fuzzable, InputKind, LoadError};

    pub struct NetImage(());

    impl NetImage {
        pub fn size(&self) -> (u32, u32) {
            (0, 0)
        }
    }

    impl Fuzzable for NetImage {
        const KINDS: &'static [InputKind] = &[InputKind::Image];
        type Input<'a> = &'a [u8];
        fn parse(_: &[u8]) -> Result<NetImage, LoadError> {
            Err(LoadError("gay-server doesn't decode images".into()))
        }
    }
}
#[path = "../../../src/network/auth.rs"]
#[allow(dead_code)]
pub mod auth;
/// The engine's version and format checks: the fetch ask's user agent
/// (src/http.rs natively; the Workers module hands it to worker.js), and a
/// package's `engine` for the `package-check` ask.
#[path = "../../../src/version.rs"]
#[allow(dead_code)]
pub mod version;
/// What the `package-check` ask needs to read a `.gay` as `gay pkg`
/// does: its archive, its manifest and its hash (src/packages/package.rs).
#[path = "../../../src/data/load_archive.rs"]
pub mod load_archive;
#[path = "../../../src/packages/pack_exports.rs"]
#[allow(dead_code)]
pub mod pack_exports;
#[path = "../../../src/packages/plugin_manifest.rs"]
#[allow(dead_code)]
pub mod plugin_manifest;
#[path = "../../../src/packages/package.rs"]
#[allow(dead_code)]
pub mod package;

pub mod asks;
pub mod blobs;
pub mod channels;
pub mod code;
pub mod config;
pub mod crypto;
pub mod files;
pub mod isolate;
pub mod oidc;
pub mod packages;
pub mod gaypkg;
pub mod password;
pub mod request;
pub mod router;
pub mod script;
pub mod script_test;
pub mod sql;
