//! `gay-engine bundle`: package one game so it runs without the repo.
//!
//!   gay-engine bundle <game-dir> --out DIR|FILE.zip [--libys FILE]
//!   gay-engine bundle <game-dir> --web --out DIR|FILE.zip [--wasm FILE]
//!
//! The desktop bundle holds this binary, libys in `lib/` and the game in
//! `game/`. Started with no arguments, the binary runs `game/` next to it (see
//! [`bundled_game`]), so the bundle starts with a double click.
//!
//! The web export is a static site: `index.html` (web/play.html), the browser
//! engine, ys.wasm, the prelude and driver this binary was built with, and the
//! game. The page and scripts are compiled in, so only ys.wasm is read from disk.

use anyhow::{bail, Context, Result};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

const PLAY_HTML: &str = include_str!("../web/play.html");
/// The scripts the player page loads, by their published names.
const WEB_FILES: &[(&str, &str)] = &[
    ("play.js", include_str!("../web/play.js")),
    ("engine.js", include_str!("../web/engine.js")),
    ("host.js", include_str!("../web/host.js")),
    ("audio.js", include_str!("../web/audio.js")),
    ("gpu.js", include_str!("../web/gpu.js")),
    ("ys.js", include_str!("../web/ys.js")),
    ("ys-worker.js", include_str!("../web/ys-worker.js")),
    ("wasi.js", include_str!("../web/wasi.js")),
    ("net.js", include_str!("../web/net.js")),
    ("fs.js", include_str!("../web/fs.js")),
    ("yaml-out.js", include_str!("../web/yaml-out.js")),
    ("vendor/js-yaml.mjs", include_str!("../web/vendor/js-yaml.mjs")),
    ("vendor/js-yaml.LICENSE", include_str!("../web/vendor/js-yaml.LICENSE")),
];

/// A game folder shipped next to the binary by `bundle`, if there is one.
pub fn bundled_game() -> Option<PathBuf> {
    let dir = std::env::current_exe().ok()?.parent()?.join("game");
    dir.join("main.ys").is_file().then_some(dir)
}

struct Opts {
    game: PathBuf,
    out: PathBuf,
    web: bool,
    libys: Option<PathBuf>,
    wasm: Option<PathBuf>,
}

const USAGE: &str = "usage:\n  gay-engine bundle <game-dir> --out DIR|FILE.zip [--libys FILE]\n  gay-engine bundle <game-dir> --web --out DIR|FILE.zip [--wasm FILE]";

fn parse(mut args: impl Iterator<Item = String>) -> Result<Opts> {
    let game = PathBuf::from(args.next().context(USAGE)?);
    let (mut out, mut web, mut libys, mut wasm) = (None, false, None, None);
    while let Some(flag) = args.next() {
        let mut val = || args.next().map(PathBuf::from).with_context(|| format!("{flag} needs a value"));
        match flag.as_str() {
            "--out" => out = Some(val()?),
            "--web" => web = true,
            "--libys" => libys = Some(val()?),
            "--wasm" => wasm = Some(val()?),
            other => bail!("unknown argument {other}\n{USAGE}"),
        }
    }
    let out = out.with_context(|| format!("bundle needs --out\n{USAGE}"))?;
    Ok(Opts { game, out, web, libys, wasm })
}

pub fn run(args: impl Iterator<Item = String>) -> Result<()> {
    let o = parse(args)?;
    if !o.game.join("main.ys").is_file() {
        bail!("{} has no main.ys", o.game.display());
    }
    let name = game_name(&o.game);
    let mut sink = Sink::open(&o.out)?;
    let built = if o.web { web(&o, &name, &mut sink) } else { desktop(&o, &name, &mut sink) };
    let n = sink.count;
    // finish (or drop) closes the zip before a failed one is removed.
    let done = match built {
        Ok(()) => sink.finish(),
        Err(e) => {
            drop(sink);
            Err(e)
        }
    };
    if let Err(e) = done {
        // Sink::open only takes a new or empty folder, so nothing else is lost.
        let _ = if o.out.is_dir() { fs::remove_dir_all(&o.out) } else { fs::remove_file(&o.out) };
        return Err(e);
    }
    println!("bundled {name} ({}, {n} files) into {}", if o.web { "web" } else { "desktop" }, o.out.display());
    Ok(())
}

fn game_name(dir: &Path) -> String {
    let abs = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
    abs.file_name().and_then(|n| n.to_str()).unwrap_or("game").to_string()
}

//------------------------------------------------------------------ desktop

fn desktop(o: &Opts, name: &str, sink: &mut Sink) -> Result<()> {
    let exe = std::env::current_exe().context("finding the gay-engine binary")?;
    let exe_name = exe.file_name().and_then(|n| n.to_str()).unwrap_or("gay-engine").to_string();
    sink.file(&exe_name, &fs::read(&exe).with_context(|| format!("reading {}", exe.display()))?, true)?;

    let libys = match &o.libys {
        Some(p) => p.clone(),
        None => crate::ys::find_libys().context(
            "could not find libys to bundle. Run scripts/get-libys.sh, or pass --libys FILE",
        )?,
    };
    let lib_name = libys.file_name().and_then(|n| n.to_str()).context("bad libys path")?;
    let bytes = fs::read(&libys).with_context(|| format!("reading {}", libys.display()))?;
    sink.file(&format!("lib/{lib_name}"), &bytes, true)?;

    copy_tree(&o.game, "game", sink, &|rel| {
        // Save slots belong to whoever plays; don't ship the author's.
        !(rel == Path::new("saves") || rel.starts_with("saves/"))
    })?;
    let readme = format!(
        "{name}, made with GAY Engine\n\n\
         Start {exe_name} (double-click it, or run ./{exe_name} from this folder).\n\
         With no arguments it runs the game in game/. Saves go to game/saves/.\n\n\
         The YAMLScript runtime is in lib/{lib_name}; keep it next to the binary.\n\
         {exe_name} run game --record FILE records a session, and\n\
         {exe_name} replay game FILE plays one back.\n\n\
         GAY Engine is under the MIT License (LICENSE.txt). The software it is built\n\
         from is listed, with its licenses, in THIRD_PARTY_NOTICES.txt.\n"
    );
    sink.file("LICENSE.txt", crate::licenses::LICENSE.as_bytes(), false)?;
    sink.file("THIRD_PARTY_NOTICES.txt", crate::licenses::NOTICES.as_bytes(), false)?;
    sink.file("README.txt", readme.as_bytes(), false)
}

//---------------------------------------------------------------------- web

fn web(o: &Opts, name: &str, sink: &mut Sink) -> Result<()> {
    let wasm = match &o.wasm {
        Some(p) => p.clone(),
        None => find_wasm().context(
            "could not find web/ys.wasm.gz. Run scripts/get-ys-wasm.sh, or pass --wasm FILE \
             (ys.wasm, gzipped or not)",
        )?,
    };
    let bytes = fs::read(&wasm).with_context(|| format!("reading {}", wasm.display()))?;
    // Under a .wasm name so hosts that only serve web types still serve it;
    // the worker gunzips it when it starts with the gzip header.
    sink.file("ys-gz.wasm", &bytes, false)?;
    // The wgpu renderer (scripts/build-web-render.sh), when it is built;
    // without it the page draws with Canvas 2D and no shaders.
    match find_render_pkg() {
        Some(pkg) => {
            for f in ["gay_render_web.js", "gay_render_web_bg.wasm"] {
                let p = pkg.join(f);
                sink.file(&format!("render/pkg/{f}"), &fs::read(&p).with_context(|| format!("reading {}", p.display()))?, false)?;
            }
        }
        None => eprintln!("note: web/render/pkg is not built (scripts/build-web-render.sh), so the export draws without shaders"),
    }
    // The physics (scripts/build-web-physics.sh), when it is built; games
    // that use physics need it.
    match find_physics_pkg() {
        Some(pkg) => {
            for f in ["gay_physics_web.js", "gay_physics_web_bg.wasm"] {
                let p = pkg.join(f);
                sink.file(&format!("physics/pkg/{f}"), &fs::read(&p).with_context(|| format!("reading {}", p.display()))?, false)?;
            }
        }
        None => eprintln!("note: web/physics/pkg is not built (scripts/build-web-physics.sh), so games that use physics will not run"),
    }

    // Same names as web/build-artifact.sh, but the metas point at this layout.
    let metas = format!(
        "<meta name=\"ysweb-root\" content=\"./\">\n\
         <meta name=\"ysweb-game\" content=\"game/\">\n\
         <meta name=\"ysweb-game-name\" content=\"{}\">\n\
         <meta name=\"ysweb-wasm\" content=\"ys-gz.wasm\">\n",
        html_escape(name)
    );
    let html = PLAY_HTML
        .replacen("<title>GAY Engine</title>", &format!("{metas}<title>{}</title>", html_escape(name)), 1);
    sink.file("index.html", html.as_bytes(), false)?;
    for (file, text) in WEB_FILES {
        sink.file(file, text.as_bytes(), false)?;
    }
    sink.file("src/prelude.ys", crate::game::PRELUDE.as_bytes(), false)?;
    sink.file("src/driver.ys", crate::game::DRIVER.as_bytes(), false)?;

    sink.file("game/main.ys", &fs::read(o.game.join("main.ys"))?, false)?;
    // src/*.ys and plugins/<name>/*.ys load before main.ys; the browser
    // can't list a folder, so sources.json says which, in load order.
    let mut names = Vec::new();
    let main = o.game.join("main.ys");
    for p in crate::game::sources(&o.game).into_iter().filter(|p| *p != main) {
        let rel = p.strip_prefix(&o.game).unwrap_or(&p);
        let name = rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
        sink.file(&format!("game/{name}"), &fs::read(&p)?, false)?;
        names.push(name);
    }
    sink.file("game/sources.json", serde_json::to_string(&names)?.as_bytes(), false)?;
    if o.game.join("assets").is_dir() {
        copy_tree(&o.game.join("assets"), "game/assets", sink, &|_| true)?;
    }
    // The browser can't list a folder, so data/*.json goes as one data.json,
    // the way web/serve.py serves it.
    let data = crate::save::read_data(&o.game)?;
    sink.file("game/data.json", serde_json::to_string(&data)?.as_bytes(), false)?;
    // scenes/ and prefabs/ go the same way, already parsed, as one scenes.json.
    let scenes = crate::scenes::Scenes::read(&o.game)?;
    if !scenes.is_empty() {
        sink.file("game/scenes.json", scenes.0.to_string().as_bytes(), false)?;
    }

    // Netlify and Cloudflare Pages read this; it makes the page cross-origin
    // isolated, which browsers without WebAssembly JSPI need.
    sink.file(
        "_headers",
        b"/*\n  Cross-Origin-Opener-Policy: same-origin\n  Cross-Origin-Embedder-Policy: require-corp\n",
        false,
    )?;
    let readme = format!(
        "{name}, made with GAY Engine: a static web export.\n\n\
         Put this folder on any static web host and open index.html.\n\
         Opening the file straight from disk does not work: it has to be served.\n\
         To try it locally: python3 -m http.server, then http://localhost:8000/\n\n\
         Chrome and Edge 137+ need nothing else. Other browsers need the page served\n\
         with the headers in _headers (Netlify and Cloudflare Pages apply that file).\n\
         The first load downloads the YAMLScript runtime, ys-gz.wasm (about 9 MB).\n\n\
         GAY Engine is under the MIT License (LICENSE.txt). The software it is built\n\
         from is listed, with its licenses, in THIRD_PARTY_NOTICES.txt.\n"
    );
    sink.file("LICENSE.txt", crate::licenses::LICENSE.as_bytes(), false)?;
    sink.file("THIRD_PARTY_NOTICES.txt", crate::licenses::WEB_NOTICES.as_bytes(), false)?;
    sink.file("README.txt", readme.as_bytes(), false)
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// The current folder and the folders above the binary (target/release/..).
fn search_dirs() -> Vec<PathBuf> {
    let mut dirs = vec![PathBuf::from(".")];
    if let Some(d) = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)) {
        dirs.extend(d.ancestors().take(4).map(Path::to_path_buf));
    }
    dirs
}

/// web/ys.wasm.gz in one of the [`search_dirs`].
fn find_wasm() -> Option<PathBuf> {
    search_dirs().into_iter().map(|d| d.join("web/ys.wasm.gz")).find(|p| p.is_file())
}

/// web/render/pkg (the built wgpu renderer) in one of the [`search_dirs`].
fn find_render_pkg() -> Option<PathBuf> {
    search_dirs().into_iter().map(|d| d.join("web/render/pkg")).find(|p| p.join("gay_render_web_bg.wasm").is_file())
}

/// web/physics/pkg (the built physics) in one of the [`search_dirs`].
fn find_physics_pkg() -> Option<PathBuf> {
    search_dirs().into_iter().map(|d| d.join("web/physics/pkg")).find(|p| p.join("gay_physics_web_bg.wasm").is_file())
}

//--------------------------------------------------------------------- files

/// Copy every file under `src` to `dest/` in the bundle, skipping dotfiles
/// and anything `keep` rejects (it gets the path relative to `src`).
fn copy_tree(src: &Path, dest: &str, sink: &mut Sink, keep: &dyn Fn(&Path) -> bool) -> Result<()> {
    let mut stack = vec![PathBuf::new()];
    while let Some(rel) = stack.pop() {
        let dir = src.join(&rel);
        let mut entries: Vec<_> = fs::read_dir(&dir)
            .with_context(|| format!("reading {}", dir.display()))?
            .collect::<Result<_, _>>()?;
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let file_name = e.file_name();
            let Some(n) = file_name.to_str() else { continue };
            let r = rel.join(n);
            // Also skip the bundle itself, when --out is inside the game folder.
            if n.starts_with('.') || !keep(&r) || sink.is_output(&e.path()) {
                continue;
            }
            let ty = e.file_type()?;
            if ty.is_dir() {
                stack.push(r);
            } else if ty.is_file() || e.path().is_file() {
                let to = format!("{dest}/{}", r.to_string_lossy().replace('\\', "/"));
                sink.file(&to, &fs::read(e.path())?, false)?;
            }
        }
    }
    Ok(())
}

/// Where the bundle goes: a new folder, or a .zip with one top-level folder
/// named after the zip.
enum Out {
    Dir(PathBuf),
    Zip(zip::ZipWriter<fs::File>, String),
}

struct Sink {
    out: Out,
    count: usize,
    /// The output folder or zip, resolved, so copy_tree never reads it.
    path: Option<PathBuf>,
}

impl Sink {
    fn open(path: &Path) -> Result<Sink> {
        let out = if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip")) {
            if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
                fs::create_dir_all(parent)?;
            }
            let file = fs::File::create(path).with_context(|| format!("creating {}", path.display()))?;
            let top = path.file_stem().and_then(|s| s.to_str()).unwrap_or("game").to_string();
            Out::Zip(zip::ZipWriter::new(file), top)
        } else {
            // Never write into a folder that has other things in it, so stale
            // files from an older bundle can't end up in a new one.
            if fs::read_dir(path).is_ok_and(|mut d| d.next().is_some()) {
                bail!("{} is not empty; pick a new folder or delete it first", path.display());
            }
            fs::create_dir_all(path).with_context(|| format!("creating {}", path.display()))?;
            Out::Dir(path.to_path_buf())
        };
        Ok(Sink { out, count: 0, path: path.canonicalize().ok() })
    }

    fn is_output(&self, p: &Path) -> bool {
        self.path.is_some() && p.canonicalize().ok() == self.path
    }

    fn file(&mut self, rel: &str, bytes: &[u8], exec: bool) -> Result<()> {
        self.count += 1;
        match &mut self.out {
            Out::Dir(root) => {
                let p = root.join(rel);
                fs::create_dir_all(p.parent().unwrap())?;
                fs::write(&p, bytes).with_context(|| format!("writing {}", p.display()))?;
                #[cfg(unix)]
                if exec {
                    use std::os::unix::fs::PermissionsExt;
                    fs::set_permissions(&p, fs::Permissions::from_mode(0o755))?;
                }
            }
            Out::Zip(z, top) => {
                let opts = zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Deflated)
                    .unix_permissions(if exec { 0o755 } else { 0o644 })
                    .large_file(bytes.len() as u64 >= u32::MAX as u64);
                z.start_file(format!("{top}/{rel}"), opts)?;
                z.write_all(bytes)?;
            }
        }
        Ok(())
    }

    fn finish(self) -> Result<()> {
        if let Out::Zip(z, _) = self.out {
            z.finish()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("gay-bundle-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        let _ = fs::remove_file(&p);
        p
    }

    fn sample_game(tag: &str) -> PathBuf {
        let g = tmp(&format!("{tag}-game"));
        fs::create_dir_all(g.join("assets/sub")).unwrap();
        fs::create_dir_all(g.join("data")).unwrap();
        fs::create_dir_all(g.join("saves")).unwrap();
        fs::write(g.join("main.ys"), "!ys-0\n").unwrap();
        fs::create_dir_all(g.join("src")).unwrap();
        fs::write(g.join("src/util.ys"), "!ys-0\n").unwrap();
        fs::create_dir_all(g.join("plugins/trail")).unwrap();
        fs::write(g.join("plugins/trail/05-trail.ys"), "!ys-0\n").unwrap();
        fs::write(g.join("assets/sub/a.png"), [1, 2, 3]).unwrap();
        fs::write(g.join("data/level.json"), r#"{"n": 1}"#).unwrap();
        fs::create_dir_all(g.join("scenes")).unwrap();
        fs::write(g.join("scenes/start.yaml"), "entities:\n- id: hero\n  pos: [1, 2]\n").unwrap();
        fs::write(g.join("saves/main.json"), "{}").unwrap();
        fs::write(g.join(".hidden"), "x").unwrap();
        g
    }

    fn args(v: &[&str]) -> impl Iterator<Item = String> {
        v.iter().map(|s| s.to_string()).collect::<Vec<_>>().into_iter()
    }

    #[test]
    fn web_export_to_folder() {
        let g = sample_game("web");
        let wasm = tmp("ys.wasm.gz");
        fs::write(&wasm, [0x1f, 0x8b, 0]).unwrap();
        let out = tmp("web");
        run(args(&[g.to_str().unwrap(), "--web", "--out", out.to_str().unwrap(), "--wasm", wasm.to_str().unwrap()]))
            .unwrap();
        for f in ["index.html", "play.js", "engine.js", "net.js", "vendor/js-yaml.mjs", "audio.js", "gpu.js", "ys-gz.wasm", "src/prelude.ys", "src/driver.ys",
                  "game/main.ys", "game/src/util.ys", "game/plugins/trail/05-trail.ys", "game/sources.json", "game/assets/sub/a.png", "game/data.json", "_headers"] {
            assert!(out.join(f).is_file(), "missing {f}");
        }
        let names: Vec<String> = serde_json::from_str(&fs::read_to_string(out.join("game/sources.json")).unwrap()).unwrap();
        assert_eq!(names, ["plugins/trail/05-trail.ys", "src/util.ys"]);
        assert!(!out.join("game/saves").exists());
        let data: serde_json::Value = serde_json::from_str(&fs::read_to_string(out.join("game/data.json")).unwrap()).unwrap();
        assert_eq!(data["level"]["n"], 1);
        let scenes: serde_json::Value = serde_json::from_str(&fs::read_to_string(out.join("game/scenes.json")).unwrap()).unwrap();
        assert_eq!(scenes["scenes"]["start"]["entities"][0]["id"], "hero");
        assert_eq!(scenes["prefabs"], serde_json::json!({}));
        let html = fs::read_to_string(out.join("index.html")).unwrap();
        assert!(html.contains(r#"<meta name="ysweb-game" content="game/">"#));
        // A second bundle into the same, now non-empty, folder is refused.
        assert!(run(args(&[g.to_str().unwrap(), "--web", "--out", out.to_str().unwrap(), "--wasm", wasm.to_str().unwrap()])).is_err());
        let _ = fs::remove_dir_all(&out);
    }

    #[test]
    fn out_inside_the_game_folder() {
        let lib = tmp("inside-libys.so");
        fs::write(&lib, b"x").unwrap();
        for (tag, out) in [("in-dir", "dist"), ("in-zip", "dist.zip")] {
            let g = sample_game(tag);
            let out = g.join(out);
            run(args(&[g.to_str().unwrap(), "--out", out.to_str().unwrap(), "--libys", lib.to_str().unwrap()])).unwrap();
            if out.is_dir() {
                assert!(!out.join("game/dist").exists());
            } else {
                let z = zip::ZipArchive::new(fs::File::open(&out).unwrap()).unwrap();
                let names: Vec<String> = z.file_names().map(|n| n.unwrap().into_owned()).collect();
                assert!(!names.iter().any(|n| n.ends_with("dist.zip")), "{names:?}");
            }
            let _ = fs::remove_dir_all(&g);
        }
    }

    #[test]
    fn desktop_bundle_to_zip() {
        let g = sample_game("zip");
        let lib = tmp("libys.so.0.0.0");
        fs::write(&lib, b"not really libys").unwrap();
        let out = tmp("bundle.zip");
        let out = out.with_file_name(format!("{}.zip", out.file_name().unwrap().to_str().unwrap()));
        run(args(&[g.to_str().unwrap(), "--out", out.to_str().unwrap(), "--libys", lib.to_str().unwrap()])).unwrap();
        let mut z = zip::ZipArchive::new(fs::File::open(&out).unwrap()).unwrap();
        let top = out.file_stem().unwrap().to_str().unwrap();
        let names: Vec<String> = z.file_names().map(|n| n.unwrap().into_owned()).collect();
        let lib_entry = format!("{top}/lib/{}", lib.file_name().unwrap().to_str().unwrap());
        for n in [lib_entry.as_str(), &format!("{top}/game/main.ys"), &format!("{top}/game/assets/sub/a.png"),
                  &format!("{top}/game/data/level.json"), &format!("{top}/README.txt")] {
            assert!(names.iter().any(|x| x == n), "missing {n} in {names:?}");
        }
        assert!(!names.iter().any(|n| n.contains("/saves/") || n.contains(".hidden")), "{names:?}");
        let exe = std::env::current_exe().unwrap();
        let exe_entry = format!("{top}/{}", exe.file_name().unwrap().to_str().unwrap());
        assert_eq!(z.by_name(&exe_entry).unwrap().unix_mode().map(|m| m & 0o777), Some(0o755));
        let _ = fs::remove_file(&out);
    }
}
