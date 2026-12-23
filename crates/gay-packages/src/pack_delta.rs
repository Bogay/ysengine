//! Updating a kept game package by fetching only what changed (#915): the
//! desktop's side of the http effect's `"from"` (docs/prelude/http.md, "Game
//! packages"). The planning is crates/gay-formats/src/load_archive/delta.rs, which the
//! browser uses too; the ranges come from crates/gay-http (`RangeRead`).
//!
//! The unsigned index only decides what to fetch. The rebuilt folder is
//! checked as a whole download is (its hash is the one asked for, its
//! signature verifies) and must be signed by the owner of the old copy, then
//! kept the same way ([`super::runtime_packs::keep_unpacked`]). Anything
//! else, `None`: the package is downloaded whole as if `"from"` was not given.

use super::runtime_packs::{self as packs, VERDICT};
use gay_http::{PackAsk, RangeRead};
use gay_formats::load_archive::delta::{self, Limits, Source};
use gay_formats::package;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::Path;

/// The most bytes of an update held in memory at once; a bigger one is
/// downloaded whole, to disk.
const MAX_FETCH: u64 = 128 << 20;

/// Keep the game package `ask` names (its `hash`) as an update of the kept
/// one `ask.from`, from `src`'s ranges (crates/gay-http `HttpHooks::game_delta`): the
/// game's answer, as a whole download's with `"delta" true`, or None.
pub fn keep_game_delta(src: &mut dyn RangeRead, ask: &PackAsk) -> Option<Value> {
    let (Some(want), Some(from)) = (&ask.hash, &ask.from) else { return None };
    match update(src, ask, want, from, packs::verify_within) {
        Ok(v) => Some(v),
        Err(why) => {
            gay_formats::note!("http: {}: not updated from {from} by ranges ({why}): downloading it whole", ask.name);
            None
        }
    }
}

/// `verify` gives the verdict on a signature in at most the time given
/// (`packs::verify_within`: it fetches the signer's DID document; tests give
/// their own).
type Verify = fn(&[u8], &str, std::time::Duration) -> Value;

fn update(src: &mut dyn RangeRead, ask: &PackAsk, want: &str, from: &str, verify: Verify) -> Result<Value, String> {
    use std::sync::atomic::Ordering::Relaxed;
    let old = packs::kept_game(from).ok_or("the old copy is not kept here")?;
    let old_verdict = std::fs::read_to_string(old.join(VERDICT)).ok().and_then(|t| gay_formats::load::load::<gay_formats::load::Yaml>(&t).ok()).map(|y| y.0).ok_or("the old copy has no verdict")?;
    // A failed verdict names the DID the signature claimed: only a verified one is the signer.
    let old_did = old_verdict
        .get("did")
        .and_then(Value::as_str)
        .filter(|d| !d.is_empty() && old_verdict["verified"] == true)
        .ok_or("the old copy's signer is unknown (its signature was not verified)")?;
    let hints = old_hints(&old)?;
    let base = packs::base().ok_or("no user data folder (HOME is not set)")?;
    std::fs::create_dir_all(&base).map_err(|e| format!("making {}: {e}", base.display()))?;
    let limits = Limits { pack: gay_http::MAX_GAME_PACK, total: gay_formats::load_archive::MAX_GAME_TOTAL, fetch: MAX_FETCH };
    let src = std::cell::RefCell::new(src);
    let r = delta::rebuild(
        &mut |n| src.borrow_mut().tail(n),
        &mut |a, b| src.borrow_mut().range(a, b),
        want,
        hints,
        limits,
        &mut |got, size| {
            ask.progress.0.0.store(got, Relaxed);
            ask.progress.0.1.store(size, Relaxed);
        },
    )?;
    // The new folder: reused files linked (or copied) from the old one, the
    // rest as fetched.
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let root = base.join(format!("delta-{}-{}.part", std::process::id(), N.fetch_add(1, Relaxed)));
    let _leftovers = packs::Leftovers(vec![root.clone()]);
    // A folder an earlier run left under the same name (its process id reused)
    // goes first: the rebuild only creates files, never opens one that's there.
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join(package::META_DIR)).map_err(|e| format!("making {}: {e}", root.display()))?;
    fill(&root, &old, &r.files)?;
    // The engine's own files are written new (renamed into place), never through a
    // link to the old copy a reused file could be.
    packs::write_new(&root.join(package::INDEX), &r.index).map_err(|e| e.to_string())?;
    let paths: Vec<String> = r.files.iter().map(|f| f.path.clone()).collect();
    let hash = packs::tree_hash_on_disk(&root, &paths)?;
    if hash != want {
        return Err(format!("the rebuilt files' hash is {hash}"));
    }
    // Reuse stops at the owner of the old copy.
    let signature = r.signature.ok_or("it is unsigned")?;
    let signed = gay_core::pack_check::read_signature(&signature).map_err(|v| v["why"].as_str().unwrap_or("unreadable").to_string())?;
    if signed.did != old_did {
        return Err(format!("signed by {}, not by the old copy's {old_did}", signed.did));
    }
    // The DID document is fetched in the time the request's network time left, and counts against it.
    let src = src.into_inner();
    let left = src.left().unwrap_or(std::time::Duration::from_secs(60));
    let started = std::time::Instant::now();
    let verdict = verify(&signature, &hash, left);
    src.spend(started.elapsed());
    if verdict["verified"] != true {
        return Err(format!("its signature doesn't verify: {}", verdict["why"].as_str().unwrap_or("?")));
    }
    packs::write_new(&root.join(package::SIGNATURE), &signature).map_err(|e| e.to_string())?;
    packs::keep_unpacked(&root, &paths, &hash, &verdict)?;
    Ok(json!({
        "ok": true, "status": 200, "pack": ask.name, "hash": hash, "size": r.size, "files": paths.len(),
        "game": r.game, "signature": verdict, "delta": true, "fetched": r.fetched,
    }))
}

/// The files of the old copy by SHA-256, as its index lists them (a hint:
/// each file is checked as it is reused).
fn old_hints(old: &Path) -> Result<HashMap<String, String>, String> {
    let text = std::fs::read_to_string(old.join(package::INDEX)).map_err(|e| format!("the old index: {e}"))?;
    let index = gay_formats::load::load::<gay_formats::load::Yaml>(&text).map_err(|e| format!("the old index: {e}"))?.0;
    let mut out = HashMap::new();
    for f in index.get("files").and_then(Value::as_array).into_iter().flatten() {
        if let (Some(p), Some(sha)) = (f.get("path").and_then(Value::as_str), f.get("sha256").and_then(Value::as_str))
            && gay_formats::load_archive::safe_path(p)
        {
            out.entry(sha.to_string()).or_insert_with(|| p.to_string());
        }
    }
    Ok(out)
}

/// Write the new package's files into `root`: reused ones from the old copy
/// `old`, the rest as fetched. No file is opened that is there already: the
/// index is unsigned, and on a disk that ignores case (or Unicode form, or a
/// trailing dot) two of its paths can be one file, which may be a link to the
/// old copy that a running game reads. Such a clash fails the update.
fn fill(root: &Path, old: &Path, files: &[delta::Planned]) -> Result<(), String> {
    for f in files {
        let at = root.join(&f.path);
        if let Some(parent) = at.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("making {}: {e}", parent.display()))?;
        }
        match &f.source {
            Source::Bytes(b) => write_fresh(&at, b).map_err(|e| format!("writing {}: {e}", at.display()))?,
            Source::Old(p) => reuse(&old.join(p), &at, &f.sha256, f.size).map_err(|e| format!("{p}: {e}"))?,
        }
    }
    Ok(())
}

/// Write a file that must not be there yet.
fn write_fresh(at: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(at)?;
    f.write_all(bytes)
}

/// Put the old copy's file at `to`, once it has the SHA-256 and size the new
/// index gives: a hard link, or a copy where the disk can't link. `to` must
/// not be there yet.
fn reuse(from: &Path, to: &Path, sha256: &str, size: u64) -> Result<(), String> {
    use sha2::{Digest, Sha256};
    let mut f = std::fs::File::open(from).map_err(|e| e.to_string())?;
    let mut h = Sha256::new();
    let len = std::io::copy(&mut f, &mut h).map_err(|e| e.to_string())?;
    let hex: String = h.finalize().iter().map(|x| format!("{x:02x}")).collect();
    if len != size || hex != sha256 {
        return Err("it changed on disk since it was kept".into());
    }
    match std::fs::hard_link(from, to) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err(format!("{} is there already (two of the index's paths are one file here)", to.display())),
        // A disk that can't link: a copy, into a new file.
        Err(_) => {
            let mut src = std::fs::File::open(from).map_err(|e| e.to_string())?;
            let mut dst = std::fs::OpenOptions::new().write(true).create_new(true).open(to).map_err(|e| format!("{}: {e}", to.display()))?;
            std::io::copy(&mut src, &mut dst).map(|_| ()).map_err(|e| e.to_string())
        }
    }
}

#[cfg(test)]
mod tests;
