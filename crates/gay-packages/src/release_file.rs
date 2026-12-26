//! The release statement `gay bundle --sign` writes beside a game package
//! (docs/release-statements.md): `<name>.release.json` in the package's
//! folder, which lists every version bundled there, newest first, signed
//! again with each new one.

use crate::bundle::GamePackage;
use anyhow::{bail, Context, Result};
use gay_formats::release;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// How long a statement may be used: a mirror can hand out an old one for
/// at most this long.
pub const LIFETIME: u64 = 30 * 24 * 3600;

/// What the author adds to this version's entry.
#[derive(Debug, Default, Clone)]
pub struct Extra {
    /// The config's `shared`: the shared-state keys the world asks its hub
    /// to write, signed into `wants`.
    pub shared: Option<Value>,
    /// The oldest version whose state this one takes over while it runs.
    pub migrates_from: Option<String>,
    /// Versions to mark yanked.
    pub yank: Vec<String>,
}

/// Write (or update) the release statement of the signed package `p`,
/// written at `out` from a game with `config`. Gives the file and the
/// address to publish it at.
pub fn write(out: &Path, p: &GamePackage, config: &gay_core::game::Config, extra: &Extra) -> Result<(PathBuf, String)> {
    let id = config.id.as_deref().context("a release statement needs the game's id")?;
    let version = p.version.as_deref().context("a release statement needs the game's version")?;
    let (domain, name) = gay_formats::plugin_manifest::parse_id(id).map_err(|e| anyhow::anyhow!("{e}"))?;
    let dir = out.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let file = dir.join(format!("{name}.release.json"));
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let (before, last_seq) = earlier(&file, id)?;
    let mut entry = json!({"version": version, "hash": p.hash, "urls": [out.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()], "published": now});
    let mut wants = crate::bundle::wants(config).unwrap_or_else(|| json!({}));
    if let Some(relay) = &config.relay {
        wants["relay"] = json!([relay]);
    }
    let shared: Vec<&str> = extra.shared.as_ref().and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    if !shared.is_empty() {
        wants["shared"] = json!(shared);
    }
    entry["wants"] = wants;
    // The same package again (to sign the statement anew before it
    // expires): what its entry said stays.
    if let Some(old) = before.iter().find(|r| r.get("version").and_then(Value::as_str) == Some(version) && r.get("hash") == entry.get("hash")) {
        for k in ["published", "migrates-from", "yanked"] {
            if let Some(v) = old.get(k) {
                entry[k] = v.clone();
            }
        }
    }
    if let Some(m) = &extra.migrates_from {
        entry["migrates-from"] = json!(m);
    }
    let mut releases: Vec<Value> = before.into_iter().filter(|r| r.get("version").and_then(Value::as_str) != Some(version)).collect();
    releases.push(entry);
    for v in &extra.yank {
        let Some(r) = releases.iter_mut().find(|r| r.get("version").and_then(Value::as_str) == Some(v.as_str())) else {
            bail!("--yank {v}: {name}.release.json lists no version {v}");
        };
        r["yanked"] = json!(true);
    }
    releases.sort_by(|a, b| {
        let (a, b) = (a.get("version").and_then(Value::as_str).unwrap_or(""), b.get("version").and_then(Value::as_str).unwrap_or(""));
        if crate::sandbox_storage::older(a, b) { std::cmp::Ordering::Greater } else if crate::sandbox_storage::older(b, a) { std::cmp::Ordering::Less } else { std::cmp::Ordering::Equal }
    });
    // Later than any statement before it, even one signed this second.
    let seq = now.max(last_seq + 1);
    let did = gay_formats::package::did_of(&domain);
    let statement = json!({"id": id, "did": did, "seq": seq, "expires": seq + LIFETIME, "releases": releases}).to_string();
    let key = crate::pkg::signing_key(&domain)?;
    let sig = ed25519_dalek::Signer::sign(&key, &release::message(&statement)).to_bytes();
    let key_id = format!("{did}#{}", gay_formats::package::KEY_FRAGMENT);
    let text = format!("{}\n", serde_json::to_string_pretty(&release::file(&statement, &key_id, &sig))?);
    std::fs::write(&file, text).with_context(|| format!("writing {}", file.display()))?;
    Ok((file, format!("https://{domain}/.well-known/gay/{name}.json")))
}

/// The releases and seq of the statement already in `file`, if it is one
/// for `id` (none: a new one).
fn earlier(file: &Path, id: &str) -> Result<(Vec<Value>, u64)> {
    let Ok(text) = std::fs::read_to_string(file) else { return Ok((Vec::new(), 0)) };
    let doc = gay_formats::load::load::<gay_formats::load::Json>(text.as_bytes()).map_err(|e| anyhow::anyhow!("{}: {e}", file.display()))?.0;
    let st = release::read(&doc).and_then(|s| release::statement(&s)).map_err(|e| anyhow::anyhow!("{}: {e} (remove it to start a new one)", file.display()))?;
    if st.id != id {
        bail!("{} is the release statement of {}, not {id}", file.display(), st.id);
    }
    Ok((st.value.get("releases").and_then(Value::as_array).cloned().unwrap_or_default(), st.seq))
}

#[cfg(test)]
mod tests {
    use std::fs;

    /// `gay bundle --sign` writes the statement beside the package: signed,
    /// each signing newer, the same version replacing its entry.
    #[test]
    fn bundle_sign_writes_the_release_statement() {
        let _guard = gay_core::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let pk = crate::pkg::tests::signing();
        let dir = std::env::temp_dir().join(format!("gay-release-file-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let g = dir.join("farm");
        fs::create_dir_all(&g).unwrap();
        fs::write(g.join("main.ys"), "!ys-0\ndefn config()::\n  title: Farm\n  package: {id: bogay.dev/farm, version: \"1.2.0\", shared: [items]}\n  http: {hosts: [api.example.com]}\n  online: {relay: wss://relay.example.org}\n").unwrap();
        let out = dir.join("farm-1.2.0.gay");
        let bundle = |extra: &[&str]| {
            let mut a = vec![g.to_str().unwrap().to_string(), "--out".into(), out.to_str().unwrap().into(), "--sign".into()];
            a.extend(extra.iter().map(|s| s.to_string()));
            crate::bundle::run(a.into_iter(), &crate::test_notices::TestNotices)
        };
        let read = || {
            let f = gay_formats::release::read(&serde_json::from_slice(&fs::read(dir.join("farm.release.json")).unwrap()).unwrap()).unwrap();
            gay_formats::release::verify(&f, &pk).unwrap();
            gay_formats::release::statement(&f).unwrap()
        };
        bundle(&[]).unwrap();
        let first = read();
        let r = &first.value["releases"][0];
        assert_eq!((first.id.as_str(), first.did.as_str(), r["version"].as_str(), r["urls"][0].as_str()), ("bogay.dev/farm", "did:web:bogay.dev", Some("1.2.0"), Some("farm-1.2.0.gay")));
        assert_eq!(r["wants"], serde_json::json!({"http": ["api.example.com"], "net": true, "relay": ["wss://relay.example.org"], "shared": ["items"]}));
        assert_eq!(first.expires, first.seq + super::LIFETIME);
        bundle(&["--migrates-from", "1.0.0", "--yank", "1.2.0"]).unwrap();
        let again = read();
        assert!(again.seq > first.seq, "signed again: a newer seq");
        let rs = again.value["releases"].as_array().unwrap();
        assert_eq!((rs.len(), rs[0]["yanked"].as_bool(), rs[0]["migrates-from"].as_str()), (1, Some(true), Some("1.0.0")));
        bundle(&[]).unwrap();
        let renewed = read();
        assert!(renewed.seq > again.seq);
        assert_eq!(renewed.value["releases"], again.value["releases"], "the same package: its entry stays as it was");
        let e = bundle(&["--yank", "0.9.0"]).unwrap_err().to_string();
        assert!(e.contains("lists no version 0.9.0"), "{e}");
        let e = crate::bundle::run([g.to_str().unwrap(), "--out", out.to_str().unwrap(), "--yank", "1.0.0"].map(String::from).into_iter(), &crate::test_notices::TestNotices).unwrap_err().to_string();
        assert!(e.contains("--sign"), "{e}");
        let _ = fs::remove_dir_all(&dir);
    }
}
