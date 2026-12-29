//! The `fs` requests only the editor game answers (crates/gay-core/src/files.rs
//! `EditorFs`): `pkg`, the package manager (crates/gay-packages/src/pkg.rs: git, HTTP,
//! code written into plugins/), and `code` on a gay-server app, checked as
//! `gay-server lint` does (gay-server-core code.rs). The core's `Files`
//! reaches them only through [`EDITOR`], which `gay edit` and `gay lint` hand
//! it.

use gay_core::files::EditorFs;
use serde_json::Value;
use std::path::Path;

#[derive(Debug)]
pub struct Editor {
    /// A person sits at the window, so the editor may ask whether to install
    /// a plugin a project needs. Without one (`--cmd`) it only names it.
    pub asks: bool,
}

/// The editor's requests, for [`gay_core::files::Files::editor`].
pub static EDITOR: Editor = Editor { asks: true };

/// The same for `gay edit --cmd`.
pub static EDITOR_CMD: Editor = Editor { asks: false };

impl EditorFs for Editor {
    fn pkg(&self, root: &Path, r: &Value) -> Result<Value, String> {
        gay_packages::pkg::answer(root, r)
    }

    fn server_main(&self, dir: &Path) -> Option<String> {
        server_app(dir).map(|a| a.main)
    }

    fn server_code(&self, dir: &Path, r: &Value, main: Option<&str>) -> Result<Value, String> {
        let config = server_app(dir).unwrap_or_default();
        gay_server_core::code::answer(r, &config, main, &gay_server_core::plugins::manifests(dir, &config.requires))
    }

    fn allow(&self) -> Result<Value, String> {
        match gay_packages::pkg::editor_root() {
            Some(root) => gay_packages::editor_allow::read(&root).map(|m| if m.is_empty() { Value::Null } else { Value::Object(m) }).map_err(|e| format!("{e:#}")),
            None => Ok(Value::Null),
        }
    }

    fn offers(&self, editor: &Path, root: &Path) -> Value {
        let mut v = gay_packages::pkg::offers(editor, root);
        if !v.is_null() {
            v["ask"] = self.asks.into();
        }
        v
    }
}

/// The app.yaml of the gay-server app in dir (docs/server.md), when dir is
/// one; an app.yaml that doesn't parse reads as the default settings, so
/// the code is still checked as the app's.
pub fn server_app(dir: &Path) -> Option<gay_server_core::config::AppConfig> {
    let text = std::fs::read_to_string(dir.join("app.yaml")).ok()?;
    Some(gay_server_core::isolate::config_from_text(&text).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use gay_core::files::{Access, Files};
    use serde_json::json;

    #[test]
    fn the_editor_answers_pkg_and_a_server_apps_code() {
        let root = gay_test_tmp::dir().join(format!("gay-editor-fs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("main.ys"), "!ys-0\n").unwrap();
        let mut ed = Files::new(&root, Access::Write);
        ed.editor = Some(&super::EDITOR);
        let a = ed.answer(&[json!({"fs": "pkg", "id": "p", "op": "list"})]);
        assert_eq!(a["p"], json!({"packages": []}));

        let app = root.join("app");
        std::fs::create_dir_all(&app).unwrap();
        std::fs::write(app.join("app.yaml"), "main: app.ys\n").unwrap();
        std::fs::write(app.join("app.ys"), "!ys-0\ndefn home(req): draw-rect(0 0 1 1)\nroutes =:: [[GET, /, home]]\n").unwrap();
        let lint = json!({"fs": "code", "id": "c", "op": "lint", "root": "app"});
        let a = ed.answer(std::slice::from_ref(&lint));
        let problems = a["c"]["problems"].as_array().unwrap_or_else(|| panic!("{a}"));
        assert!(problems.iter().any(|p| p["rule"] == "unknown-name"), "draw-rect is no server function: {a}");
        // A game's Files checks it as a game's, with the game prelude.
        let a = Files::new(&root, Access::Read).answer(&[lint]);
        assert!(!a["c"]["problems"].as_array().is_some_and(|p| p.iter().any(|p| p["rule"] == "unknown-name")), "{a}");
        let _ = std::fs::remove_dir_all(&root);
    }
}
