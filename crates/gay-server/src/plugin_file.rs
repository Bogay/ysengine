//! The `plugin-file` ask natively (gay-server-core's plugin_file module
//! checks it): the files are read, given to a module made for this call, and
//! what it gives is kept.

use crate::storage::Slot;
use gay_guest_abi::Val;
use gay_server_core::blobs::{self, missing, Source};
use gay_server_core::plugin_file::{args, failed, find, gave, numbers_only, too_big, Ask, MAX_BYTES, TYPE};
use gay_server_core::plugins::Plugin;
use serde_json::Value;
use std::time::Instant;

/// Do the ask on this thread; the module stops at `deadline`.
pub fn perform(ask: Ask, plugins: &[Plugin], db: &Slot, deadline: Instant, now_ms: u64) -> Value {
    run(ask, plugins, db, deadline, now_ms).unwrap_or_else(|a| a)
}

fn run(ask: Ask, plugins: &[Plugin], db: &Slot, deadline: Instant, now_ms: u64) -> Result<Value, Value> {
    let (p, f) = find(plugins, &ask.function).map_err(failed)?;
    let p = &plugins[p];
    let own = args(&ask).map_err(failed)?;
    let store = db.get().map_err(failed)?;
    // Every size before any file is read.
    let mut rows = Vec::new();
    for key in &ask.from {
        rows.push(db.blobs.row(store, key).map_err(failed)?.ok_or_else(|| missing(key))?.meta);
    }
    if rows.iter().map(|m| m.size).sum::<u64>() > MAX_BYTES as u64 {
        return Err(too_big());
    }
    let mut vals = Vec::new();
    for m in rows {
        vals.push(Val::Bytes(db.blobs.read(&m.sha256, 0, m.size).map_err(failed)?));
    }
    vals.extend(own);
    let answer = crate::wasm::call_once(p, f, vals, deadline).transpose().ok_or_else(|| numbers_only(&ask.function))?;
    let bytes = gave(&p.name, ask.to.as_deref(), answer)?;
    let put = blobs::Ask::Put { key: ask.to.unwrap_or_default(), from: Source::Bytes(bytes), content_type: Some(ask.content_type.unwrap_or_else(|| TYPE.into())) };
    Ok(db.blob(put, None, MAX_BYTES, now_ms))
}
