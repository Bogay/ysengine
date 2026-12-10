//! The mixed-infix check (`vector((a * b) + (c / 2) d)`) finds nothing in the
//! repo's own YS: no game, plugin or prelude file passes an operator after a
//! parenthesised group on purpose.

use std::path::{Path, PathBuf};

fn ys_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if path.is_dir() {
            if !name.starts_with('.')
                && !matches!(
                    name.as_str(),
                    "target" | "out" | "lib" | "node_modules" | "pkg" | "fuzz"
                )
            {
                ys_files(&path, out);
            }
        } else if name.ends_with(".ys") {
            out.push(path);
        }
    }
}

#[test]
fn repo_files_have_no_mixed_infix_in_calls() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = Vec::new();
    ys_files(&root, &mut files);
    assert!(files.len() > 50, "found only {} .ys files", files.len());
    let mut bad = Vec::new();
    for f in &files {
        let text = std::fs::read_to_string(f).unwrap();
        let src = if text.trim_start_matches('\u{feff}').starts_with("!ys") {
            text
        } else {
            format!("!ys-0\n{text}")
        };
        if let Err(e) = gay_ys_host::compile_spanned(&src, &f.display().to_string())
            && e.message().contains("parenthesised group")
        {
            bad.push(e.to_string());
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
