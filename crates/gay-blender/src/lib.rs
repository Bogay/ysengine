//! GAY Engine's `blender` plugin: a source that runs Blender in the
//! background to read a `.blend` file and export it to glTF (`.glb`), for the
//! editor's Blender import (editor/plugins/blender-import, docs/blender.md).
//!
//! It has no functions, only a source (#490), so the work happens off the
//! game's thread and the answer comes in a later input:
//!
//! ```yaml
//! - {source: blender, call: find, id: b}                  # {path, version}
//! # inspect and export answer {result: "<JSON text>", file, seconds} (export
//! # also out, bytes, staged): `result` is what Blender's script found, as
//! # text for the game to read with json/load.
//! - {source: blender, call: inspect, id: i, args: {file: models/robot.blend}}
//! - {source: blender, call: export, id: e, args: {file: models/robot.blend, out: assets/robot.glb}}
//! ```
//!
//! - Paths are relative to the game's folder (the folder being edited, in the
//!   editor) and must stay inside it: no absolute paths, no `..`.
//! - Blender is found from `args.blender`, then `$BLENDER`, then `blender` on
//!   PATH, then where its installers put it. Without one every call fails with
//!   [`NOT_FOUND`], which says how to get it.
//! - Blender runs with `--factory-startup` (no add-ons or preferences of the
//!   user's, so every machine exports the same) and `--disable-autoexec` (a
//!   `.blend`'s own scripts never run).
//! - An export goes to a hidden file beside `out` ([`staged_name`]) and is
//!   renamed onto it once Blender is done, so a game reloading the `.glb`
//!   never reads half of one. With `stage: true` it stays there (the answer's
//!   `staged`) and the caller moves it: the editor does, with fs effects, so
//!   the engine knows the mesh changed and draws the new one.
//! - The browser has no Blender: every call fails there.

use gay_plugin::source::{Json, SourceBackend, SourceOp, SourceOpKind};
use gay_plugin::{NativeFunction, NativePlugin};
use std::path::{Path, PathBuf};

pub struct Blender;

/// What a call says when there is no Blender.
pub const NOT_FOUND: &str = "Blender was not found. Install it from blender.org (4.0 or newer), then put it on PATH or set the BLENDER environment variable to the program (on macOS, Blender.app/Contents/MacOS/Blender), and start the editor again";

/// The most a run of Blender may take.
pub const TIMEOUT_SECS: u64 = 300;

static OPS: &[SourceOp] = &[
    SourceOp { name: "find", kind: SourceOpKind::Call, args: "{blender?}", doc: "the Blender program and its version" },
    SourceOp {
        name: "inspect",
        kind: SourceOpKind::Call,
        args: "{file blender?}",
        doc: "what a .blend holds: objects, meshes, armatures, actions",
    },
    SourceOp {
        name: "export",
        kind: SourceOpKind::Call,
        args: "{file out options? stage? blender?}",
        doc: "export a .blend to a .glb (each action an animation); stage: leave it at `staged` for the caller to move",
    },
];

impl NativePlugin for Blender {
    fn name(&self) -> &'static str {
        "blender"
    }
    fn description(&self) -> &'static str {
        "Runs Blender in the background to export .blend files to glTF (the editor's Blender import)."
    }
    fn functions(&self) -> &'static [NativeFunction] {
        &[]
    }
    fn version(&self) -> Option<&'static str> {
        Some(env!("CARGO_PKG_VERSION"))
    }
    fn license(&self) -> Option<&'static str> {
        Some(env!("CARGO_PKG_LICENSE"))
    }
    fn source(&self) -> Option<Box<dyn SourceBackend>> {
        // No folder: every path is refused.
        Some(Box::new(Backend { root: None }))
    }
    fn source_in(&self, dir: &Path) -> Option<Box<dyn SourceBackend>> {
        Some(Box::new(Backend { root: Some(dir.to_path_buf()) }))
    }
    fn source_ops(&self) -> &'static [SourceOp] {
        OPS
    }
}

/// The source for one game: its folder.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub struct Backend {
    root: Option<PathBuf>,
}

impl SourceBackend for Backend {
    fn call(&mut self, op: &str, args: &Json) -> Result<Json, String> {
        #[cfg(target_arch = "wasm32")]
        {
            let _ = args;
            Err(format!("blender {op}: Blender import needs the desktop editor"))
        }
        #[cfg(not(target_arch = "wasm32"))]
        match op {
            "find" => {
                let (path, version) = run::find(args.get("blender").and_then(Json::as_str))?;
                Ok(serde_json::json!({"path": path.to_string_lossy(), "version": version}))
            }
            "inspect" | "export" => {
                let root = self.root.as_deref().ok_or("blender: this game has no folder to work in")?;
                run::blend(root, op, args)
            }
            _ => Err(format!("blender has no call {op}")),
        }
    }
}

/// Where an export to `out` (a checked path) is written first: a hidden
/// file beside it, `assets/.robot.glb.export.glb`.
pub fn staged_name(out: &str) -> String {
    match out.rsplit_once('/') {
        Some((dir, name)) => format!("{dir}/.{name}.export.glb"),
        None => format!(".{out}.export.glb"),
    }
}

/// `p` as a path inside `root`, if it is a relative one that stays there
/// (by its parts; symlinks are checked once the file exists).
pub fn inside(root: &Path, p: &str, ext: &str) -> Result<PathBuf, String> {
    if p.is_empty() {
        return Err(format!("a {ext} path is needed"));
    }
    let rel = Path::new(p);
    let mut out = root.to_path_buf();
    for c in rel.components() {
        match c {
            std::path::Component::Normal(s) => out.push(s),
            std::path::Component::CurDir => {}
            _ => return Err(format!("{p}: give a path inside the game's folder (no absolute paths or ..)")),
        }
    }
    if !p.to_lowercase().ends_with(ext) {
        return Err(format!("{p} is not a {ext} file"));
    }
    if p.contains('\\') {
        return Err(format!("{p}: use / between folders"));
    }
    Ok(out)
}

#[cfg(not(target_arch = "wasm32"))]
mod run {
    use super::*;
    use std::io::Read;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    const SCRIPT: &str = include_str!("blender.py");
    const MARK: &str = "GAY-BLENDER-RESULT ";
    const FAIL: &str = "GAY-BLENDER-ERROR ";

    /// Where Blender's installers put it, newest first where a folder has
    /// a version in its name.
    fn usual_places() -> Vec<PathBuf> {
        let mut v = Vec::new();
        if cfg!(target_os = "macos") {
            v.push(PathBuf::from("/Applications/Blender.app/Contents/MacOS/Blender"));
            if let Some(h) = std::env::var_os("HOME") {
                v.push(Path::new(&h).join("Applications/Blender.app/Contents/MacOS/Blender"));
            }
        } else if cfg!(windows) {
            for var in ["ProgramFiles", "ProgramFiles(x86)"] {
                let Some(pf) = std::env::var_os(var) else { continue };
                let base = Path::new(&pf).join("Blender Foundation");
                let mut dirs: Vec<PathBuf> = std::fs::read_dir(&base).map(|r| r.flatten().map(|e| e.path()).collect()).unwrap_or_default();
                dirs.sort();
                v.extend(dirs.into_iter().rev().map(|d| d.join("blender.exe")));
            }
        } else {
            v.push(PathBuf::from("/snap/bin/blender"));
            v.push(PathBuf::from("/var/lib/flatpak/exports/bin/org.blender.Blender"));
            if let Some(h) = std::env::var_os("HOME") {
                v.push(Path::new(&h).join(".local/share/flatpak/exports/bin/org.blender.Blender"));
            }
        }
        v
    }

    fn on_path(name: &str) -> Option<PathBuf> {
        let exts: &[&str] = if cfg!(windows) { &[".exe", ""] } else { &[""] };
        std::env::split_paths(&std::env::var_os("PATH")?).find_map(|d| exts.iter().map(|e| d.join(format!("{name}{e}"))).find(|p| p.is_file()))
    }

    /// The program to run: `given`, `$BLENDER`, `blender` on PATH, then the
    /// usual places.
    pub fn program(given: Option<&str>) -> Result<PathBuf, String> {
        if let Some(g) = given.filter(|g| !g.is_empty()) {
            let p = PathBuf::from(g);
            return if p.is_file() { Ok(p) } else { Err(format!("Blender is not at {g}")) };
        }
        if let Some(b) = std::env::var_os("BLENDER").filter(|b| !b.is_empty()) {
            let p = PathBuf::from(&b);
            return if p.is_file() { Ok(p) } else { Err(format!("BLENDER is set to {}, which is not a file", p.display())) };
        }
        on_path("blender").or_else(|| usual_places().into_iter().find(|p| p.is_file())).ok_or_else(|| NOT_FOUND.to_string())
    }

    /// Run `cmd`, waiting at most `limit`: (exit ok, stdout, stderr).
    fn output(mut cmd: Command, limit: Duration) -> Result<(bool, String, String), String> {
        let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| format!("could not start Blender: {e}"))?;
        // Read both pipes on threads, so a full pipe never stops Blender.
        let drain = |r: Option<Box<dyn Read + Send>>| {
            std::thread::spawn(move || {
                let mut s = Vec::new();
                if let Some(mut r) = r {
                    let _ = r.read_to_end(&mut s);
                }
                String::from_utf8_lossy(&s).into_owned()
            })
        };
        let out = drain(child.stdout.take().map(|r| Box::new(r) as Box<dyn Read + Send>));
        let err = drain(child.stderr.take().map(|r| Box::new(r) as Box<dyn Read + Send>));
        let start = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(s)) => break s,
                Ok(None) if start.elapsed() > limit => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!("Blender took longer than {} s and was stopped", limit.as_secs()));
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(20)),
                Err(e) => return Err(format!("Blender: {e}")),
            }
        };
        Ok((status.success(), out.join().unwrap_or_default(), err.join().unwrap_or_default()))
    }

    /// The program and its version (`4.0.2`).
    pub fn find(given: Option<&str>) -> Result<(PathBuf, String), String> {
        let p = program(given)?;
        let mut cmd = Command::new(&p);
        cmd.arg("--version");
        let (ok, out, _) = output(cmd, Duration::from_secs(60))?;
        let version = out.lines().find_map(|l| l.trim().strip_prefix("Blender ")).map(|v| v.trim().to_string());
        match version {
            Some(v) if ok => Ok((p, v)),
            _ => Err(format!("{} does not answer --version as Blender does", p.display())),
        }
    }

    /// What went wrong: the helper's own reason, else the last lines of
    /// Blender's log that say.
    fn why(out: &str, err: &str) -> String {
        if let Some(m) = out.lines().find_map(|l| l.strip_prefix(FAIL)) {
            return m.trim().to_string();
        }
        let lines: Vec<&str> = out
            .lines()
            .chain(err.lines())
            .map(str::trim)
            .filter(|l| !l.is_empty() && (l.contains("Error") || l.contains("error:") || l.starts_with("Traceback") || l.contains("Exception")))
            .collect();
        let tail = &lines[lines.len().saturating_sub(4)..];
        if tail.is_empty() { "Blender stopped with an error".to_string() } else { tail.join(" | ") }
    }

    /// `inspect` or `export` the `.blend` at args.file.
    pub fn blend(root: &Path, op: &str, args: &Json) -> Result<Json, String> {
        let s = |k: &str| args.get(k).and_then(Json::as_str).unwrap_or("");
        let file = inside(root, s("file"), ".blend")?;
        if !file.is_file() {
            return Err(format!("{} not found", s("file")));
        }
        check_real(root, &file, s("file"))?;
        let mut req = serde_json::json!({"op": op});
        let mut target = None;
        if op == "export" {
            let out = inside(root, s("out"), ".glb")?;
            let dir = out.parent().expect("inside root");
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", s("out")))?;
            check_real(root, dir, s("out"))?;
            let tmp = root.join(staged_name(s("out")));
            req["out"] = tmp.to_string_lossy().into();
            if let Some(o) = args.get("options") {
                req["options"] = options(o)?;
            }
            target = Some((tmp, out));
        }
        let program = program(args.get("blender").and_then(Json::as_str))?;
        let mut cmd = Command::new(&program);
        cmd.current_dir(root)
            .args(["--background", "--factory-startup", "--disable-autoexec", "-noaudio"])
            .arg(&file)
            .args(["--python-exit-code", "1", "--python-expr", SCRIPT, "--"])
            .arg(req.to_string());
        let started = Instant::now();
        let ran = output(cmd, Duration::from_secs(TIMEOUT_SECS));
        let (ok, out, err) = match ran {
            Ok(r) => r,
            Err(e) => {
                if let Some((tmp, _)) = &target {
                    let _ = std::fs::remove_file(tmp);
                }
                return Err(e);
            }
        };
        // The script's answer stays JSON text, under "result": the editor
        // reads it with YS's json/load (outside input is parsed only by the
        // engine's fuzzed parsers; see clippy.toml).
        let answer = out.lines().find_map(|l| l.strip_prefix(MARK)).map(|j| serde_json::json!({"result": j.trim()}));
        let mut answer = match answer {
            Some(a) if ok => a,
            _ => {
                if let Some((tmp, _)) = &target {
                    let _ = std::fs::remove_file(tmp);
                }
                return Err(format!("{}: {}", s("file"), why(&out, &err)));
            }
        };
        if let Some((tmp, out)) = target {
            let bytes = std::fs::metadata(&tmp).map_err(|e| format!("Blender wrote no {}: {e}", s("out")))?.len();
            if args.get("stage") == Some(&Json::Bool(true)) {
                // The caller moves it into place itself (the editor, with fs
                // effects, so the engine reloads the mesh).
                answer["staged"] = staged_name(s("out")).into();
            } else {
                std::fs::rename(&tmp, &out).map_err(|e| format!("{}: {e}", s("out")))?;
            }
            answer["out"] = s("out").into();
            answer["bytes"] = bytes.into();
        }
        answer["file"] = s("file").into();
        answer["seconds"] = ((started.elapsed().as_secs_f64() * 10.0).round() / 10.0).into();
        Ok(answer)
    }

    /// The export options a game may set: the glTF exporter's own names
    /// (`export_*`, `use_*`), with plain values.
    fn options(o: &Json) -> Result<Json, String> {
        let m = o.as_object().ok_or("options: a map of the glTF exporter's options")?;
        for (k, v) in m {
            let name_ok = (k.starts_with("export_") || k.starts_with("use_")) && k.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
            if !name_ok {
                return Err(format!("options: {k} is not a glTF exporter option (export_* or use_*)"));
            }
            if k == "export_format" {
                return Err("options: export_format is always GLB".into());
            }
            if !(v.is_boolean() || v.is_number() || v.is_string()) {
                return Err(format!("options: {k} wants a yes/no, a number or a word"));
            }
        }
        Ok(o.clone())
    }

    /// A path that exists must really be inside root (no symlink out).
    fn check_real(root: &Path, p: &Path, shown: &str) -> Result<(), String> {
        let r = root.canonicalize().map_err(|e| format!("the game's folder: {e}"))?;
        let q = p.canonicalize().map_err(|e| format!("{shown}: {e}"))?;
        if q.starts_with(&r) { Ok(()) } else { Err(format!("{shown} leads out of the game's folder")) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_stay_inside() {
        let r = Path::new("/g");
        assert_eq!(inside(r, "models/a.blend", ".blend").unwrap(), PathBuf::from("/g/models/a.blend"));
        assert!(inside(r, "../a.blend", ".blend").is_err());
        assert!(inside(r, "/etc/a.blend", ".blend").is_err());
        assert!(inside(r, "a/../../a.blend", ".blend").is_err());
        assert!(inside(r, "a.txt", ".blend").is_err());
        assert!(inside(r, "", ".blend").is_err());
        assert!(inside(r, "assets/a.GLB", ".glb").is_ok());
    }

    #[test]
    fn no_folder_no_files() {
        let mut b = Blender.source().unwrap();
        let e = b.call("inspect", &serde_json::json!({"file": "a.blend"})).unwrap_err();
        assert!(e.contains("no folder"), "{e}");
        assert!(b.call("nope", &Json::Null).unwrap_err().contains("no call nope"));
    }

    #[test]
    fn a_missing_program_says_so() {
        let mut b = Blender.source_in(Path::new(".")).unwrap();
        let e = b.call("find", &serde_json::json!({"blender": "/no/such/blender"})).unwrap_err();
        assert!(e.contains("not at /no/such/blender"), "{e}");
    }

    /// Runs only where Blender is installed (GAY_BLENDER_TESTS=1): exports
    /// a .blend made by Blender itself, with a mesh and an action.
    #[test]
    fn exports_with_a_real_blender() {
        if std::env::var_os("GAY_BLENDER_TESTS").is_none() {
            gay_test_skip::skip("blender", "a real Blender runs only with GAY_BLENDER_TESTS=1");
            return;
        }
        let dir = std::env::temp_dir().join(format!("gay-blender-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("models")).unwrap();
        let make = "import bpy\nbpy.ops.mesh.primitive_cube_add()\no=bpy.context.object\no.name='Box'\no.location.x=0\no.keyframe_insert('location',frame=1)\no.location.x=2\no.keyframe_insert('location',frame=24)\no.animation_data.action.name='Slide'\nimport sys\nbpy.ops.wm.save_as_mainfile(filepath=sys.argv[-1])\n";
        let st = std::process::Command::new(run::program(None).unwrap())
            .args(["--background", "--factory-startup", "--python-expr", make, "--"])
            .arg(dir.join("models/box.blend"))
            .output()
            .unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        let mut b = Blender.source_in(&dir).unwrap();
        let info = b.call("inspect", &serde_json::json!({"file": "models/box.blend"})).unwrap();
        assert!(info["result"].as_str().unwrap().contains(r#""actions": [{"frames": [1.0, 24.0], "name": "Slide"}]"#), "{info}");
        let e = b.call("export", &serde_json::json!({"file": "models/box.blend", "out": "assets/box.glb"})).unwrap();
        assert_eq!(e["out"], "assets/box.glb");
        let glb = std::fs::read(dir.join("assets/box.glb")).unwrap();
        assert_eq!(&glb[..4], b"glTF");
        assert!(!dir.join("assets/.box.glb.export.glb").exists());
        let st = b.call("export", &serde_json::json!({"file": "models/box.blend", "out": "assets/box.glb", "stage": true})).unwrap();
        assert_eq!(st["staged"], "assets/.box.glb.export.glb");
        assert!(dir.join("assets/.box.glb.export.glb").is_file());
        assert_eq!(staged_name("a.glb"), ".a.glb.export.glb");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
