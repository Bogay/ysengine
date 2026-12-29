//! What an `fs` request's `"scope"` lets it touch: `{"plugin" name "read"
//! [glob ...] "write" [glob ...]}`, with `"set" true` when the lists are the user's and not
//! the plugin's own. The scene editor puts one on every
//! request that comes back from a plugin whose plugin.yaml has `wants:`
//! (editor/src/25-tools.ys, docs/plugins.md "Files an editor plugin may
//! touch"), and [`crate::fs_check::check`] refuses a path outside it, on the
//! desktop and in the browser alike. A request without one is limited to the
//! folder only.
//!
//! It keeps a plugin to what it says it does; it is no wall against one that
//! means harm, as all of an editor's YS code shares one program.

use crate::fs_check::{Op, Request, Target};
use gay_formats::pack_exports::glob;
use serde_json::Value;

struct Scope {
    plugin: String,
    /// The user set the lists.
    set: bool,
    read: Vec<String>,
    write: Vec<String>,
}

fn scope_of(v: &Value) -> Result<Scope, String> {
    let bad = || format!("scope wants {{\"plugin\" name \"read\" [glob ...] \"write\" [glob ...]}}, not {v}");
    let m = v.as_object().ok_or_else(bad)?;
    let list = |k: &str| match m.get(k) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(a)) => a.iter().map(|x| x.as_str().map(str::to_string).ok_or_else(bad)).collect(),
        Some(_) => Err(bad()),
    };
    Ok(Scope { plugin: m.get("plugin").and_then(Value::as_str).ok_or_else(bad)?.to_string(), set: m.get("set") == Some(&Value::Bool(true)), read: list("read")?, write: list("write")? })
}

/// May something the glob `pat` matches be inside the folder `path`?
fn reaches(pat: &str, path: &str) -> bool {
    let mut p = pat.split('/');
    path.split('/').filter(|s| !s.is_empty()).all(|part| match p.clone().next() {
        Some("**") => true,
        Some(a) => {
            p.next();
            glob(a, part)
        }
        None => false,
    }) && p.next().is_some()
}

impl Scope {
    fn refuse(&self, verb: &str, path: &str, key: &str, globs: &[String]) -> String {
        let has = if globs.is_empty() { "lists none".to_string() } else { format!("lists {}", globs.join(", ")) };
        if self.set {
            return format!("the plugin {} may not {verb} {path:?}: your list for it {has} under {key} (gay pkg allow --editor {})", self.plugin, self.plugin);
        }
        format!("the plugin {} may not {verb} {path:?}: its plugin.yaml {has} (wants: files: {key})", self.plugin)
    }

    /// What a plugin may write it may read too.
    fn read(&self, path: &str) -> Result<(), String> {
        let ok = self.read.iter().chain(&self.write).any(|g| glob(g, path));
        if ok { Ok(()) } else { Err(self.refuse("read", path, "read", &self.read)) }
    }

    /// A folder is listed (or watched) when a readable file may be in it.
    fn look(&self, path: &str) -> Result<(), String> {
        if self.read.iter().chain(&self.write).any(|g| reaches(g, path)) { Ok(()) } else { self.read(path) }
    }

    fn write(&self, path: &str) -> Result<(), String> {
        if self.write.iter().any(|g| glob(g, path)) { Ok(()) } else { Err(self.refuse("write", path, "write", &self.write)) }
    }

    /// The package manager's requests: a pack reads its files and writes
    /// `out`, a whole game's reads everything, an upload reads its file, and
    /// the rest change plugins/.
    fn pkg(&self, r: &Value) -> Result<(), String> {
        let s = |k: &str| r.get(k).and_then(Value::as_str).unwrap_or("");
        match s("op") {
            "pack" => {
                for f in r.get("files").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
                    self.read(f)?;
                }
                self.write(s("out"))
            }
            "game" => {
                self.whole("pack")?;
                self.write(s("out"))
            }
            "upload" => self.read(s("file")),
            _ => self.write("plugins"),
        }
    }

    /// Something that reads any file there is.
    fn whole(&self, what: &str) -> Result<(), String> {
        if self.read.iter().chain(&self.write).any(|g| g == "**") {
            Ok(())
        } else {
            let whose = if self.set { "your list for it" } else { "its plugin.yaml" };
            Err(format!("the plugin {} may not {what} the whole folder: {whose} doesn't have ** under read", self.plugin))
        }
    }
}

fn shown(t: &Target) -> String {
    format!("{}{}", if t.user { crate::fs_check::USER } else { "" }, t.parts.join("/"))
}

/// Refuse the checked request `req` (of `r`) when it leaves `r`'s scope.
/// What the player picks in a dialog and the engine's own files are open to all.
pub fn check(r: &Value, req: &Request) -> Result<(), String> {
    let Some(v) = r.get("scope").filter(|v| !v.is_null()) else { return Ok(()) };
    let scope = scope_of(v)?;
    let path = shown(&req.at);
    match &req.op {
        Op::List => scope.look(&path),
        Op::Read { .. } | Op::Handle | Op::Offer { .. } => scope.read(&path),
        Op::Write { .. } | Op::WriteBytes { .. } | Op::WriteCanvas { .. } | Op::WriteScreen | Op::WriteSound { .. } | Op::Delete | Op::Import { .. } => scope.write(&path),
        Op::Mkdir if scope.write.iter().any(|g| reaches(g, &path)) => Ok(()),
        Op::Mkdir => scope.write(&path),
        Op::Rename { to, .. } => scope.write(&path).and_then(|()| scope.write(&shown(to))),
        Op::Copy { to, .. } => scope.read(&path).and_then(|()| scope.write(&shown(to))),
        Op::Watch { paths } => paths.iter().try_for_each(|p| scope.look(p.trim_end_matches('/'))),
        Op::Code => scope.whole("check the code of"),
        Op::Pkg => scope.pkg(r),
        Op::Engine { .. } | Op::StopSound | Op::SaveAs { .. } | Op::SaveCanvas { .. } | Op::OpenFile { .. } => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fs_check::{check, Rules};
    use serde_json::json;

    fn ask(mut r: Value, read: &[&str], write: &[&str]) -> Result<(), String> {
        r["scope"] = json!({"plugin": "art", "read": read, "write": write});
        check(&r, &Rules::default()).map(|_| ())
    }

    #[test]
    fn a_plugin_reads_and_writes_what_it_lists() {
        let (r, w): (&[&str], &[&str]) = (&["**/*.blend", "data/*.yaml"], &["assets/**"]);
        let ok = |q: Value| ask(q.clone(), r, w).unwrap_or_else(|e| panic!("{q}: {e}"));
        let no = |q: Value| ask(q.clone(), r, w).expect_err(&q.to_string());
        ok(json!({"fs": "read", "path": "a.blend"}));
        ok(json!({"fs": "read", "path": "art/deep/a.blend"}));
        ok(json!({"fs": "read", "path": "assets/a.png"}));   // writable, so readable
        ok(json!({"fs": "write", "path": "assets/new/a.txt", "text": ""}));
        ok(json!({"fs": "rename", "path": "assets/a", "to": "assets/b"}));
        ok(json!({"fs": "copy", "path": "data/a.yaml", "to": "assets/a.yaml"}));
        ok(json!({"fs": "copy", "file": "picked-1", "to": "assets/a.png"}));
        ok(json!({"fs": "mkdir", "path": "assets"}));
        ok(json!({"fs": "watch", "paths": ["a.blend", "assets/"]}));
        ok(json!({"fs": "read", "path": "engine://notices.yaml"}));
        ok(json!({"fs": "open-file"}));
        let e = no(json!({"fs": "write", "path": "scenes/a.yaml", "text": ""}));
        assert_eq!(e, "the plugin art may not write \"scenes/a.yaml\": its plugin.yaml lists assets/** (wants: files: write)");
        no(json!({"fs": "write", "path": "data/a.yaml", "text": ""}));
        no(json!({"fs": "read", "path": "main.ys"}));
        no(json!({"fs": "read", "path": "data/deep/a.yaml"}));
        no(json!({"fs": "delete", "path": "scenes/a.yaml"}));
        no(json!({"fs": "mkdir", "path": "scenes"}));
        no(json!({"fs": "rename", "path": "assets/a", "to": "scenes/a"}));
        no(json!({"fs": "rename", "path": "scenes/a", "to": "assets/a"}));
        no(json!({"fs": "copy", "path": "main.ys", "to": "assets/a"}));
        no(json!({"fs": "copy", "file": "picked-1", "to": "a.png"}));
        no(json!({"fs": "offer", "path": "main.ys"}));
        no(json!({"fs": "code"}));
        // A path can't step out of a scope: the check before this one refuses it.
        assert!(no(json!({"fs": "write", "path": "assets/../main.ys", "text": ""})).contains(".."));
    }

    #[test]
    fn a_folder_is_listed_when_a_readable_file_may_be_in_it() {
        let list = |p: &str, r: &[&str]| ask(json!({"fs": "list", "path": p}), r, &[]).is_ok();
        assert!(list("", &["assets/**"]) && list("assets", &["assets/**"]) && list("assets/a/b", &["assets/**"]));
        assert!(list("data", &["data/sfx.yaml"]) && list("any/where", &["**/*.blend"]) && list("a1/b", &["a*/b/c"]));
        assert!(!list("scenes", &["assets/**"]) && !list("data/deep", &["data/sfx.yaml"]) && !list("", &[]));
        assert!(!list("a1/x", &["a*/b/c"]));
    }

    #[test]
    fn package_requests_count_as_what_they_touch() {
        let pkg = |q: Value, r: &[&str], w: &[&str]| ask(q, r, w).is_ok();
        let pack = json!({"fs": "pkg", "op": "pack", "files": ["scenes/a.yaml"], "out": "carts/a.gay"});
        assert!(pkg(pack.clone(), &["scenes/**"], &["carts/**"]));
        assert!(!pkg(pack.clone(), &["assets/**"], &["carts/**"]) && !pkg(pack, &["**"], &[]));
        let game = json!({"fs": "pkg", "op": "game", "out": "carts/game.gay"});
        assert!(pkg(game.clone(), &["**"], &["carts/**"]) && !pkg(game, &["scenes/**"], &["carts/**"]));
        let up = json!({"fs": "pkg", "op": "upload", "file": "carts/a.gay"});
        assert!(pkg(up.clone(), &[], &["carts/**"]) && !pkg(up, &["scenes/**"], &[]));
        assert!(pkg(json!({"fs": "pkg", "op": "add"}), &[], &["plugins/**"]) && !pkg(json!({"fs": "pkg", "op": "add"}), &["**"], &["assets/**"]));
        assert!(!pkg(json!({"fs": "pkg"}), &[], &[]));
    }

    #[test]
    fn a_list_the_user_set_says_so() {
        let r = json!({"fs": "read", "path": "a", "scope": {"plugin": "art", "set": true}});
        let e = check(&r, &Rules::default()).unwrap_err();
        assert_eq!(e, "the plugin art may not read \"a\": your list for it lists none under read (gay pkg allow --editor art)");
    }

    #[test]
    fn a_scope_that_does_not_read_refuses() {
        for bad in [json!(true), json!({}), json!({"plugin": "a", "read": "x"}), json!({"plugin": "a", "write": [1]})] {
            let r = json!({"fs": "read", "path": "a", "scope": bad});
            assert!(check(&r, &Rules::default()).unwrap_err().contains("scope wants"), "{r}");
        }
        assert!(check(&json!({"fs": "read", "path": "a", "scope": null}), &Rules::default()).is_ok());
    }
}
