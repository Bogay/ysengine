//! Writing a `.gay`: the archive and its index, for `gay pkg pack`, `gay bundle`, the editor and a
//! player's creation (creation.rs). Reading one is in load_archive.rs and package.rs.

use crate::package::{self, Files};
use serde_json::Value;

/// `files` (without `.gay/`) with their `index` (YAML) and `signature`
/// as a `.gay`: one top folder `top`, files in path order, the
/// `.gay-package` zip comment and fixed timestamps, so the same files give
/// the same bytes. `pkg pack` and `gay bundle --out FILE.gay` write this.
pub fn gay_archive(top: &str, files: &Files, index: &str, signature: Option<&str>) -> anyhow::Result<Vec<u8>> {
    use std::io::Write;
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    z.set_comment(package::GAY_COMMENT)?;
    let mut sorted: Vec<(&str, &[u8])> = files.iter().map(|(p, b)| (p.as_str(), b.as_slice())).collect();
    sorted.push((package::INDEX, index.as_bytes()));
    if let Some(sig) = signature {
        sorted.push((package::SIGNATURE, sig.as_bytes()));
    }
    sorted.sort_by(|a, b| a.0.cmp(b.0));
    for (p, b) in sorted {
        z.start_file(format!("{top}/{p}"), zip_options(p))?;
        z.write_all(b)?;
    }
    Ok(z.finish()?.into_inner())
}

/// [`package::index`] as the YAML `pkg pack` writes: the package's name, format,
/// hash and so on first, and the (long) file list last, so a person
/// reading `.gay/index.yaml` sees the hash without scrolling.
pub fn index_yaml(index: &Value) -> String {
    use crate::yaml_out::{keys, to_yaml};
    let Some(m) = index.as_object() else { return to_yaml(index) };
    let mut out = String::new();
    for k in keys(m).into_iter().filter(|k| *k != "files") {
        match m.get(k).unwrap_or(&Value::Null) {
            // A map (a game package's `game:`) as a block, which every YAML reader takes.
            v @ Value::Object(_) => out.push_str(&to_yaml(&serde_json::json!({k: v}))),
            v => out.push_str(&format!("{k}: {}", to_yaml(v))),
        }
    }
    match m.get("files").and_then(Value::as_array) {
        Some(a) if !a.is_empty() => out.push_str(&to_yaml(&serde_json::json!({"files": a}))),
        _ => out.push_str("files: []\n"),
    }
    out
}

/// Files that are compressed already (images, sounds, meshes, archives)
/// are stored, so they can be read straight out of the `.gay`; the rest
/// is deflated. Timestamps are fixed, so the same files give the same bytes.
fn zip_options(path: &str) -> zip::write::SimpleFileOptions {
    const STORED: &[&str] = &["png", "jpg", "jpeg", "webp", "gif", "ogg", "mp3", "flac", "glb", "zip", "gay", "gz", "woff2"];
    let ext = path.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    let method = if STORED.contains(&ext.as_str()) { zip::CompressionMethod::Stored } else { zip::CompressionMethod::Deflated };
    zip::write::SimpleFileOptions::default().compression_method(method).last_modified_time(zip::DateTime::default())
}
