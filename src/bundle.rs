//! `gay-engine bundle`: package one game so it runs without the repo.
//!
//!   gay-engine bundle <game-dir> --out DIR|FILE.zip [--libys FILE]
//!   gay-engine bundle <game-dir> --web --out DIR|FILE.zip [--wasm FILE] [--allow-missing]
//!
//! The game's `bundle.ignore` (gitignore syntax, see [`Ignore`]) leaves files out
//! of both; the summary says how many each line removed.
//!
//! The desktop bundle holds this binary and the game in `game/`. Started with
//! no arguments, the binary runs `game/` next to it (see [`bundled_game`]),
//! so the bundle starts with a double click. Games run on ysc, which is in
//! the binary; on libys (`--runtime libys`, or `--libys FILE`) the bundle
//! also holds libys in `lib/` and a `runtime` file that says to use it.
//!
//! The web export is a static site: `index.html` (web/play.html), the browser
//! engine, its wasm module (web/engine: ysc and the wgpu renderer), the
//! prelude and driver this binary was built with, and the game. The page and
//! scripts are compiled in; the engine's module and the physics
//! (scripts/build-web.sh builds both) are read from disk (the current folder or
//! the folders above the binary); without them, the packages of this engine's
//! release are downloaded and cached (src/web_pkgs.rs). Every export needs
//! the engine's module, which draws it; a game that uses physics is refused
//! when the physics is not built, unless `--allow-missing` says to bundle it
//! anyway. On
//! libys (`--runtime libys`, or `--wasm FILE`) the export ships ys.wasm and
//! runs on it instead.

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
    ("ysc.js", include_str!("../web/ysc.js")),
    ("wasm.js", include_str!("../web/wasm.js")),
    ("ys-worker.js", include_str!("../web/ys-worker.js")),
    ("wasi.js", include_str!("../web/wasi.js")),
    ("net.js", include_str!("../web/net.js")),
    ("fs.js", include_str!("../web/fs.js")),
    ("http.js", include_str!("../web/http.js")),
    ("codecache.js", include_str!("../web/codecache.js")),
    ("frames.js", include_str!("../web/frames.js")),
    ("profile.js", include_str!("../web/profile.js")),
    ("vendor/js-yaml.mjs", include_str!("../web/vendor/js-yaml.mjs")),
    ("vendor/js-yaml.LICENSE", include_str!("../web/vendor/js-yaml.LICENSE")),
];

/// A game folder shipped next to the binary by `bundle`, if there is one.
pub fn bundled_game() -> Option<PathBuf> {
    let dir = std::env::current_exe().ok()?.parent()?.join("game");
    dir.join("main.ys").is_file().then_some(dir)
}

/// The name a desktop bundle's game keeps its saves under: its `name` file
/// (the game folder's name when it was bundled), else the bundle folder's
/// name for bundles made before the file existed.
pub fn bundled_name() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    if let Ok(n) = fs::read_to_string(dir.join("name"))
        && !n.trim().is_empty() {
        return Some(n.trim().to_string());
    }
    let dir = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
    dir.file_name().and_then(|n| n.to_str()).map(str::to_string)
}

/// Whether `dir` is the game of the bundle this binary is in (started with
/// no arguments, or as `run game` from the bundle's folder).
pub fn is_bundled_game(dir: &Path) -> bool {
    let Some(game) = bundled_game() else { return false };
    let canon = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    canon(dir) == canon(&game)
}

/// The runtime a desktop bundle was made for: its `runtime` file, written
/// when the bundle ships libys. None means the default (ysc).
pub fn bundled_runtime() -> Option<crate::ys::Runtime> {
    let f = std::env::current_exe().ok()?.parent()?.join("runtime");
    crate::ys::Runtime::parse(fs::read_to_string(f).ok()?.trim())
}

/// Whether this bundle ships libys: asked for with `--libys`/`--wasm FILE`,
/// or the engine runs on it (`--runtime libys`).
fn ships_libys(given: bool) -> bool {
    given || crate::ys::runtime() == crate::ys::Runtime::Libys
}

struct Opts {
    game: PathBuf,
    out: PathBuf,
    web: bool,
    libys: Option<PathBuf>,
    wasm: Option<PathBuf>,
    allow_missing: bool,
}

const USAGE: &str = "usage:\n  gay-engine bundle <game-dir> --out DIR|FILE.zip [--libys FILE]\n  gay-engine bundle <game-dir> --web --out DIR|FILE.zip [--wasm FILE] [--allow-missing]";

fn parse(mut args: impl Iterator<Item = String>) -> Result<Opts> {
    let game = PathBuf::from(args.next().context(USAGE)?);
    let (mut out, mut web, mut libys, mut wasm, mut allow_missing) = (None, false, None, None, false);
    while let Some(flag) = args.next() {
        let mut val = || args.next().map(PathBuf::from).with_context(|| format!("{flag} needs a value"));
        match flag.as_str() {
            "--out" => out = Some(val()?),
            "--web" => web = true,
            "--libys" => libys = Some(val()?),
            "--wasm" => wasm = Some(val()?),
            "--allow-missing" => allow_missing = true,
            other => bail!("unknown argument {other}\n{USAGE}"),
        }
    }
    let out = out.with_context(|| format!("bundle needs --out\n{USAGE}"))?;
    Ok(Opts { game, out, web, libys, wasm, allow_missing })
}

pub fn run(args: impl Iterator<Item = String>) -> Result<()> {
    let o = parse(args)?;
    if !o.game.join("main.ys").is_file() {
        bail!("{} has no main.ys", o.game.display());
    }
    let name = game_name(&o.game);
    let mut sink = Sink::open(&o.out)?;
    let mut ignore = Ignore::load(&o.game);
    if ignore.matches(Path::new("main.ys"), false).is_some() {
        bail!("{IGNORE_FILE} leaves out main.ys, so the bundle could not start");
    }
    let built = if o.web {
        // The web export reads the game's sources, scenes and data itself, so
        // it reads them from a copy with bundle.ignore applied: it leaves out
        // the same files as the desktop bundle, .ys files and data included.
        Staged::new(&o.game, &o.out, &mut ignore).and_then(|staged| web(&o, &staged.0, &name, &mut sink))
    } else {
        desktop(&o, &name, &mut sink, &mut ignore)
    };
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
    for line in ignore.summary() {
        println!("{line}");
    }
    Ok(())
}

fn game_name(dir: &Path) -> String {
    let abs = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
    abs.file_name().and_then(|n| n.to_str()).unwrap_or("game").to_string()
}

//------------------------------------------------------------------ desktop

fn desktop(o: &Opts, name: &str, sink: &mut Sink, ignore: &mut Ignore) -> Result<()> {
    let exe = std::env::current_exe().context("finding the gay-engine binary")?;
    let exe_name = exe.file_name().and_then(|n| n.to_str()).unwrap_or("gay-engine").to_string();
    sink.file(&exe_name, &fs::read(&exe).with_context(|| format!("reading {}", exe.display()))?, true)?;

    let lib_name = if ships_libys(o.libys.is_some()) {
        crate::ys::warn_libys_deprecated();
        let libys = match &o.libys {
            Some(p) => p.clone(),
            None => crate::ys::find_libys().context(
                "could not find libys to bundle. Run scripts/get-libys.sh, or pass --libys FILE",
            )?,
        };
        let lib_name = libys.file_name().and_then(|n| n.to_str()).context("bad libys path")?.to_string();
        let bytes = fs::read(&libys).with_context(|| format!("reading {}", libys.display()))?;
        sink.file(&format!("lib/{lib_name}"), &bytes, true)?;
        sink.file("runtime", b"libys\n", false)?;
        Some(lib_name)
    } else {
        None
    };

    copy_tree(&o.game, "game", sink, &ships, Some((ignore, Path::new(""))))?;
    // The built-in packages it requires: their code is in the binary, their
    // assets and data files go beside the game (src/packs.rs looks there).
    for (name, dir) in crate::packs::all(&crate::platform::Native, &o.game) {
        if !dir.starts_with(&o.game) {
            copy_tree(&dir, &format!("game/packages/{name}"), sink, &|rel| !rel.starts_with("tests"), None)?;
        }
    }
    let runtime = match &lib_name {
        Some(lib) => format!(
            "The game runs on libys, in lib/{lib}; keep it, and the file runtime, next to the binary.\n"
        ),
        None => String::new(),
    };
    // Bundles keep saves under this name in the player's data folder.
    sink.file("name", format!("{name}\n").as_bytes(), false)?;
    let saves = if cfg!(windows) {
        format!("%APPDATA%\\{name}\\saves")
    } else if cfg!(target_os = "macos") {
        format!("~/Library/Application Support/{name}/saves")
    } else {
        format!("~/.local/share/{name}/saves, or $XDG_DATA_HOME/{name}/saves")
    };
    let readme = format!(
        "{name}, made with GAY Engine\n\n\
         Start {exe_name} (double-click it, or run ./{exe_name} from this folder).\n\
         With no arguments it runs the game in game/. Saves go to your user data\n\
         folder ({saves}), and files the game keeps for you to user/ beside\n\
         saves/; the game prints the exact path when it starts.\n\n\
         {runtime}\
         {exe_name} run game --record FILE records a session, and\n\
         {exe_name} replay game FILE plays one back.\n\n\
         GAY Engine is under the MIT License (LICENSE.txt). The software it is built\n\
         from is listed, with its licenses, in THIRD_PARTY_NOTICES.txt (and as data in\n         THIRD_PARTY_NOTICES.yaml).\n"
    );
    sink.file("LICENSE.txt", crate::licenses::LICENSE.as_bytes(), false)?;
    sink.file("THIRD_PARTY_NOTICES.txt", crate::licenses::NOTICES.as_bytes(), false)?;
    sink.file("THIRD_PARTY_NOTICES.yaml", crate::licenses::NOTICES_YAML.as_bytes(), false)?;
    sink.file("README.txt", readme.as_bytes(), false)
}

/// Which of the game folder's files a bundle takes before bundle.ignore:
/// save slots and user:// files belong to whoever plays, so not the
/// author's, and bundle.ignore is for the author too.
fn ships(rel: &Path) -> bool {
    rel != Path::new(IGNORE_FILE) && !["saves", "user"].iter().any(|d| rel.starts_with(d))
}

//---------------------------------------------------------------------- web

/// A copy of the game folder in the temp folder, with what [`ships`] and
/// bundle.ignore leave out left out; removed when dropped.
struct Staged(PathBuf);

impl Staged {
    fn new(game: &Path, out: &Path, ignore: &mut Ignore) -> Result<Staged> {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("gay-bundle-stage-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let staged = Staged(dir.join(game_name(game)));
        let mut sink = Sink::open(&staged.0)?;
        // The bundle itself, when --out is inside the game folder.
        let out = out.canonicalize().ok().zip(game.canonicalize().ok()).and_then(|(o, g)| o.strip_prefix(g).ok().map(Path::to_path_buf));
        copy_tree(game, ".", &mut sink, &|rel| ships(rel) && out.as_deref() != Some(rel), Some((ignore, Path::new(""))))?;
        Ok(staged)
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        if let Some(p) = self.0.parent() {
            let _ = fs::remove_dir_all(p);
        }
    }
}

/// The web export of `game` (the staged copy; `o.game` is the original).
fn web(o: &Opts, game: &Path, name: &str, sink: &mut Sink) -> Result<()> {
    // Check the wasm packages before anything else, so a game that needs one
    // that is not built fails at once instead of exporting a page that can't
    // draw or stops at its first physics call. The engine's module draws
    // every game (its wgpu renderer; the page has no other), and on ysc runs
    // it too.
    let (engine_pkg, physics_pkg) = match find_engine_pkg() {
        Some(e) => (e, find_physics_pkg()),
        // Not in a checkout: the packages of this engine's release (cached).
        None => match crate::web_pkgs::fetch(crate::version::VERSION) {
            Ok(p) => (p.engine, Some(p.physics)),
            Err(e) => bail!("web/engine/pkg is not built: run scripts/build-web.sh (every web export needs it to draw)\n{e:#}"),
        },
    };
    let scenes = crate::scenes::Scenes::read(&crate::platform::Native, game)?;
    let uses = Uses::of(game, &scenes)?;
    check_packages(name, &uses, physics_pkg.is_some(), o.allow_missing)?;

    let libys = ships_libys(o.wasm.is_some());
    if libys {
        crate::ys::warn_libys_deprecated();
        let wasm = match &o.wasm {
            Some(p) => p.clone(),
            None => find_wasm().context(
                "could not find web/ys.wasm.gz. Run scripts/get-libys.sh --wasm, or pass --wasm FILE \
                 (ys.wasm, gzipped or not)",
            )?,
        };
        let bytes = fs::read(&wasm).with_context(|| format!("reading {}", wasm.display()))?;
        // Under a .wasm name so hosts that only serve web types still serve it;
        // the worker gunzips it when it starts with the gzip header.
        sink.file("ys-gz.wasm", &bytes, false)?;
    }
    // The engine's module: ysc and the wgpu renderer.
    for f in ["gay_engine_web.js", "gay_engine_web_bg.wasm"] {
        let p = engine_pkg.join(f);
        sink.file(&format!("engine/pkg/{f}"), &fs::read(&p).with_context(|| format!("reading {}", p.display()))?, false)?;
    }
    // The physics (scripts/build-web.sh physics), when it is built; games
    // that use physics need it.
    match physics_pkg {
        Some(pkg) => {
            for f in ["gay_physics_web.js", "gay_physics_web_bg.wasm"] {
                let p = pkg.join(f);
                sink.file(&format!("physics/pkg/{f}"), &fs::read(&p).with_context(|| format!("reading {}", p.display()))?, false)?;
            }
        }
        None => eprintln!("note: web/physics/pkg is not built (scripts/build-web.sh), so the export has no physics"),
    }

    // Same names as web/build-artifact.sh, but the metas point at this layout.
    let runtime_metas = if libys {
        "<meta name=\"ysweb-wasm\" content=\"ys-gz.wasm\">\n<meta name=\"ysweb-runtime\" content=\"libys\">\n"
    } else {
        ""
    };
    let metas = format!(
        "<meta name=\"ysweb-root\" content=\"./\">\n\
         <meta name=\"ysweb-game\" content=\"game/\">\n\
         <meta name=\"ysweb-game-name\" content=\"{}\">\n{runtime_metas}",
        html_escape(name)
    );
    let html = PLAY_HTML
        .replacen("<title>GAY Engine</title>", &format!("{metas}<title>{}</title>", html_escape(name)), 1);
    sink.file("index.html", html.as_bytes(), false)?;
    for (file, text) in WEB_FILES {
        sink.file(file, text.as_bytes(), false)?;
    }
    sink.file("src/prelude.ys", crate::game::PRELUDE.as_bytes(), false)?;
    // On ys.wasm, the compiled prelude, so the page skips the ~10 s compile
    // on a first visit (src/codecache.rs). Without libys the page compiles
    // it. ysc compiles the prelude in well under a second and needs none.
    if libys {
        match crate::ys::Ys::open_runtime(crate::ys::Runtime::Libys).map_err(|e| e.to_string()).and_then(|ys| crate::codecache::shipped_prelude(&ys).map_err(|e| e.0)) {
            Ok(clj) => sink.file("src/prelude.clj", clj.as_bytes(), false)?,
            Err(e) => eprintln!("bundle: no compiled prelude ({e}); the page compiles it on first load"),
        }
    }
    sink.file("src/driver.ys", crate::game::DRIVER.as_bytes(), false)?;

    sink.file("game/main.ys", &fs::read(game.join("main.ys"))?, false)?;
    // src/*.ys and plugins/<name>/*.ys load before main.ys; the browser
    // can't list a folder, so sources.json says which, in load order, and
    // then the plugins' manifests (plugins/<name>/plugin.yaml).
    // The built-in packages it requires (src/game.rs game_texts) come in
    // among them as packages/<name>/<file>, their manifests after the
    // plugins'.
    let mut names = Vec::new();
    let (texts, packages) = crate::game::game_texts(&crate::platform::Native, game)?;
    for (name, text) in texts.iter().filter(|(n, _)| n != "main.ys") {
        sink.file(&format!("game/{name}"), text.as_bytes(), false)?;
        names.push(name.clone());
    }
    for p in crate::game::plugin_manifests(&crate::platform::Native, game) {
        let rel = p.strip_prefix(game).unwrap_or(&p);
        let name = rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
        sink.file(&format!("game/{name}"), &fs::read(&p)?, false)?;
        names.push(name);
    }
    for (p, f, t) in crate::game::PACKAGES {
        if *f == crate::plugin_manifest::FILE && packages.iter().any(|w| w == p) {
            let name = format!("packages/{p}/{f}");
            sink.file(&format!("game/{name}"), t.as_bytes(), false)?;
            names.push(name);
        }
    }
    sink.file("game/sources.json", serde_json::to_string(&names)?.as_bytes(), false)?;
    if game.join("assets").is_dir() {
        copy_tree(&game.join("assets"), "game/assets", sink, &|_| true, None)?;
    }
    // Each package's assets/, where the page looks for pack://<name>/<path>
    // (web/engine.js assetUrl); their data files are in scenes.json.
    for (name, dir) in crate::packs::all(&crate::platform::Native, game) {
        let rel = if dir.starts_with(game.join("plugins")) { format!("plugins/{name}") } else { format!("packages/{name}") };
        if dir.join("assets").is_dir() {
            copy_tree(&dir.join("assets"), &format!("game/{rel}/assets"), sink, &|_| true, None)?;
        }
    }
    // The browser can't list a folder, so data/*.json and data/*.yaml go as one data.json,
    // the way web/serve.py serves it.
    let data = crate::save::read_data(&crate::platform::Native, game)?;
    sink.file("game/data.json", serde_json::to_string(&data)?.as_bytes(), false)?;
    // scenes/, prefabs/, animations/, tilesets/, particles/, vfx/ and input.yaml go the same way, already parsed, as one scenes.json.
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
    let runtime = if libys {
        "Chrome and Edge 137+ need nothing else. Other browsers need the page served\n\
         with the headers in _headers (Netlify and Cloudflare Pages apply that file).\n\
         The first load downloads the YAMLScript runtime, ys-gz.wasm (about 9 MB).\n"
    } else {
        "It runs in current browsers; no special headers are needed.\n"
    };
    let readme = format!(
        "{name}, made with GAY Engine: a static web export.\n\n\
         Put this folder on any static web host and open index.html.\n\
         Opening the file straight from disk does not work: it has to be served.\n\
         To try it locally: python3 -m http.server, then http://localhost:8000/\n\n\
         {runtime}\n\
         GAY Engine is under the MIT License (LICENSE.txt). The software it is built\n\
         from is listed, with its licenses, in THIRD_PARTY_NOTICES.txt (and as data in\n         THIRD_PARTY_NOTICES.yaml).\n"
    );
    sink.file("LICENSE.txt", crate::licenses::LICENSE.as_bytes(), false)?;
    sink.file("THIRD_PARTY_NOTICES.txt", crate::licenses::WEB_NOTICES.as_bytes(), false)?;
    sink.file("THIRD_PARTY_NOTICES.yaml", crate::licenses::WEB_NOTICES_YAML.as_bytes(), false)?;
    sink.file("README.txt", readme.as_bytes(), false)
}

/// Which optional browser packages a game's code and scene files ask for.
/// It reads the source text, so it can be fooled (a physics effect made with
/// `eval`, say), but it catches every way the prelude and the docs show.
#[derive(Debug, Default, PartialEq)]
struct Uses {
    /// A `phys-` call or a `"physics"` effect in its .ys files, or an entity
    /// with a `body` in its scenes or prefabs (scene-load adds those).
    physics: bool,
}

impl Uses {
    fn of(game: &Path, scenes: &crate::scenes::Scenes) -> Result<Uses> {
        let mut u = Uses::default();
        for p in crate::game::sources(&crate::platform::Native, game) {
            let text = fs::read_to_string(&p).with_context(|| format!("reading {}", p.display()))?;
            for line in text.lines() {
                let code = strip_comment(line);
                u.physics |= has_word(code, "phys-") || code.contains("\"physics\"");
            }
        }
        u.physics |= has_body(&scenes.0);
        Ok(u)
    }
}

/// Fails (or with `allow_missing`, warns) when the game uses a package that
/// is not built.
fn check_packages(name: &str, uses: &Uses, have_physics: bool, allow_missing: bool) -> Result<()> {
    let mut missing = Vec::new();
    if uses.physics && !have_physics {
        missing.push("it uses physics, and web/physics/pkg is not built, so the export would stop at the first physics call");
    }
    if missing.is_empty() {
        return Ok(());
    }
    let why = missing.iter().map(|m| format!("  - {m}")).collect::<Vec<_>>().join("\n");
    if allow_missing {
        eprintln!("warning: bundling {name} anyway (--allow-missing):\n{why}");
        return Ok(());
    }
    bail!(
        "not bundling {name} for the web:\n{why}\n\
         Run scripts/build-web.sh to build what the browser needs, \
         or pass --allow-missing to bundle it anyway."
    )
}

/// A YS line without its `#` comment (a `#` at the start or after a space).
fn strip_comment(line: &str) -> &str {
    let t = line.trim_start();
    if t.starts_with('#') {
        return "";
    }
    line.find(" #").map_or(line, |i| &line[..i])
}

/// `word` in `code` where it is not the tail of a longer name.
fn has_word(code: &str, word: &str) -> bool {
    code.match_indices(word).any(|(i, _)| {
        !code[..i].chars().next_back().is_some_and(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '?' | '!' | '*' | '/'))
    })
}

/// Any object in a scene or prefab with a `body` map (but `body: {$delete: true}`,
/// which removes a prefab's body: docs/prelude/scene.md, "Prefab overrides").
fn has_body(v: &serde_json::Value) -> bool {
    match v {
        serde_json::Value::Object(m) => m.iter().any(|(k, v)| {
            (k == "body" && v.is_object() && v.get("$delete") != Some(&serde_json::Value::Bool(true))) || has_body(v)
        }),
        serde_json::Value::Array(a) => a.iter().any(has_body),
        _ => false,
    }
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

/// web/engine/pkg (the engine's built wasm module) in one of the [`search_dirs`].
fn find_engine_pkg() -> Option<PathBuf> {
    search_dirs().into_iter().map(|d| d.join("web/engine/pkg")).find(|p| p.join("gay_engine_web_bg.wasm").is_file())
}

/// web/physics/pkg (the built physics) in one of the [`search_dirs`].
fn find_physics_pkg() -> Option<PathBuf> {
    search_dirs().into_iter().map(|d| d.join("web/physics/pkg")).find(|p| p.join("gay_physics_web_bg.wasm").is_file())
}

//--------------------------------------------------------------------- files

/// Copy every file under `src` to `dest/` in the bundle, skipping dotfiles
/// and anything `keep` rejects (it gets the path relative to `src`). With
/// `ignore`, also what the game's bundle.ignore removes: `src` is at the
/// given path under the game folder, and the files each line removed are
/// counted.
fn copy_tree(
    src: &Path,
    dest: &str,
    sink: &mut Sink,
    keep: &dyn Fn(&Path) -> bool,
    mut ignore: Option<(&mut Ignore, &Path)>,
) -> Result<()> {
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
            let is_dir = ty.is_dir() || (!ty.is_file() && e.path().is_dir());
            if let Some((ign, base)) = ignore.as_mut()
                && let Some(line) = ign.matches(&base.join(&r), is_dir)
            {
                ign.counts[line] += if is_dir { count_files(&e.path()) } else { 1 };
                continue;
            }
            if is_dir {
                stack.push(r);
            } else if ty.is_file() || e.path().is_file() {
                let to = format!("{dest}/{}", r.to_string_lossy().replace('\\', "/"));
                sink.file(&to, &fs::read(e.path())?, false)?;
            }
        }
    }
    Ok(())
}

/// How many files `dir` holds, the ones copy_tree would skip anyway
/// (dotfiles) not counted.
fn count_files(dir: &Path) -> usize {
    let Ok(rd) = fs::read_dir(dir) else { return 0 };
    rd.filter_map(|e| e.ok())
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .map(|e| if e.path().is_dir() { count_files(&e.path()) } else { 1 })
        .sum()
}

/// The game's `bundle.ignore`: lines in `.gitignore` syntax for files the
/// bundle leaves out (desktop and web). Nothing is ignored by default.
/// Supported: `#` comments, `!` to take a match back, `/` at the start or in
/// the middle (anchors the pattern to the game folder), `/` at the end (folders
/// only), `*`, `?`, `[abc]`, `**` and `\` escapes. The last line that matches
/// wins; as in git, a file in a left-out folder can't be taken back.
#[derive(Default)]
struct Ignore {
    rules: Vec<Rule>,
    /// Per rule: the files it removed.
    counts: Vec<usize>,
}

struct Rule {
    text: String,
    negate: bool,
    dir_only: bool,
    anchored: bool,
    segs: Vec<String>,
}

/// The file name in a game folder; it is for the author, not the player.
const IGNORE_FILE: &str = "bundle.ignore";

impl Ignore {
    fn load(game: &Path) -> Ignore {
        let text = fs::read_to_string(game.join(IGNORE_FILE)).unwrap_or_default();
        Ignore::parse(&text)
    }

    fn parse(text: &str) -> Ignore {
        let mut rules = Vec::new();
        for raw in text.lines() {
            // Trailing spaces go, except one written as `\ `.
            let line = raw.trim_end_matches(['\r', ' ', '\t']);
            let line = if raw[line.len()..].starts_with(' ') && line.ends_with('\\') && !line.ends_with("\\\\") {
                &raw[..line.len() + 1]
            } else {
                line
            };
            if line.trim().is_empty() || line.starts_with('#') {
                continue;
            }
            // `\!` and `\#` start a name with those; glob() takes the `\`.
            let (negate, pat) = match line.strip_prefix('!') {
                Some(p) => (true, p),
                None => (false, line),
            };
            let (dir_only, pat) = match pat.strip_suffix('/') {
                Some(p) => (true, p),
                None => (false, pat),
            };
            let anchored = pat.contains('/');
            let segs: Vec<String> = pat.split('/').filter(|s| !s.is_empty()).map(str::to_string).collect();
            if segs.is_empty() {
                continue;
            }
            rules.push(Rule { text: raw.trim().to_string(), negate, dir_only, anchored, segs });
        }
        let counts = vec![0; rules.len()];
        Ignore { rules, counts }
    }

    /// The line that removes `rel` (a path under the game folder), if any.
    fn matches(&self, rel: &Path, is_dir: bool) -> Option<usize> {
        let parts: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
        let mut hit = None;
        for (i, r) in self.rules.iter().enumerate() {
            if r.dir_only && !is_dir {
                continue;
            }
            let ok = if r.anchored {
                seg_match(&r.segs, &parts)
            } else {
                parts.last().is_some_and(|n| glob(r.segs[0].as_bytes(), n.as_bytes()))
            };
            if ok {
                hit = if r.negate { None } else { Some(i) };
            }
        }
        hit
    }

    /// A line per rule: what it removed.
    fn summary(&self) -> Vec<String> {
        self.rules
            .iter()
            .zip(&self.counts)
            .filter(|(r, _)| !r.negate)
            .map(|(r, n)| format!("  {IGNORE_FILE}: {} removed {n} file{}", r.text, if *n == 1 { "" } else { "s" }))
            .collect()
    }
}

/// Path segments against pattern segments, `**` standing for any number of folders.
fn seg_match(pat: &[String], path: &[String]) -> bool {
    match pat.split_first() {
        None => path.is_empty(),
        Some((p, rest)) if p == "**" => {
            // A trailing `**` means everything inside, not the folder itself.
            if rest.is_empty() { !path.is_empty() } else { (0..=path.len()).any(|k| seg_match(rest, &path[k..])) }
        }
        Some((p, rest)) => path.split_first().is_some_and(|(n, tail)| glob(p.as_bytes(), n.as_bytes()) && seg_match(rest, tail)),
    }
}

/// One name against `*`, `?`, `[abc]`/`[a-z]`/`[!a]` and `\\` escapes.
fn glob(p: &[u8], s: &[u8]) -> bool {
    match p.split_first() {
        None => s.is_empty(),
        // `\x` is x itself, `*` or `?` or `[` too.
        Some((b'\\', rest)) if !rest.is_empty() => s.split_first().is_some_and(|(d, t)| rest[0] == *d && glob(&rest[1..], t)),
        Some((b'*', rest)) => (0..=s.len()).any(|k| glob(rest, &s[k..])),
        Some((b'?', rest)) => s.split_first().is_some_and(|(_, t)| glob(rest, t)),
        Some((b'[', rest)) => {
            let Some(end) = rest.iter().skip(1).position(|&c| c == b']').map(|e| e + 1) else {
                return s.first() == Some(&b'[') && glob(rest, &s[1..]);
            };
            let (set, after) = (&rest[..end], &rest[end + 1..]);
            let Some((c, t)) = s.split_first() else { return false };
            let (neg, set) = match set.first() {
                Some(b'!' | b'^') => (true, &set[1..]),
                _ => (false, set),
            };
            let mut found = false;
            let mut i = 0;
            while i < set.len() {
                if i + 2 < set.len() && set[i + 1] == b'-' {
                    found |= (set[i]..=set[i + 2]).contains(c);
                    i += 3;
                } else {
                    found |= set[i] == *c;
                    i += 1;
                }
            }
            found != neg && glob(after, t)
        }
        Some((c, rest)) => s.split_first().is_some_and(|(d, t)| c == d && glob(rest, t)),
    }
}

/// Where the bundle goes: a new folder, or a .zip with one top-level folder
/// named after the zip.
enum Out {
    Dir(PathBuf),
    Zip(Box<zip::ZipWriter<fs::File>>, String),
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
            Out::Zip(Box::new(zip::ZipWriter::new(file)), top)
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
        fs::write(g.join("plugins/trail/plugin.yaml"), "version: \"1.0\"\n").unwrap();
        fs::write(g.join("assets/sub/a.png"), [1, 2, 3]).unwrap();
        fs::write(g.join("data/level.json"), r#"{"n": 1}"#).unwrap();
        fs::create_dir_all(g.join("scenes")).unwrap();
        fs::write(g.join("scenes/start.yaml"), "entities:\n- id: hero\n  pos: [1, 2]\n").unwrap();
        fs::write(g.join("input.yaml"), "format: 1\nactions:\n  jump: [space, pad-a]\n").unwrap();
        fs::write(g.join("saves/main.json"), "{}").unwrap();
        fs::create_dir_all(g.join("user")).unwrap();
        fs::write(g.join("user/notes.txt"), "mine").unwrap();
        fs::write(g.join(".hidden"), "x").unwrap();
        g
    }

    fn args(v: &[&str]) -> impl Iterator<Item = String> + use<> {
        v.iter().map(|s| s.to_string()).collect::<Vec<_>>().into_iter()
    }

    #[test]
    fn web_export_to_folder() {
        // It compiles the prelude with libys when there is one.
        let _guard = crate::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let g = sample_game("web");
        let wasm = tmp("ys.wasm.gz");
        fs::write(&wasm, [0x1f, 0x8b, 0]).unwrap();
        let out = tmp("web");
        let made = run(args(&[g.to_str().unwrap(), "--web", "--out", out.to_str().unwrap(), "--wasm", wasm.to_str().unwrap()]));
        // Every web export needs the engine's module, which draws it.
        if find_engine_pkg().is_none() {
            let e = made.unwrap_err().to_string();
            assert!(e.contains("web/engine/pkg is not built") && e.contains("scripts/build-web.sh"), "{e}");
            eprintln!("web/engine/pkg not built; skipping the rest");
            return;
        }
        made.unwrap();
        for f in ["index.html", "play.js", "engine.js", "engine/pkg/gay_engine_web_bg.wasm", "net.js", "vendor/js-yaml.mjs", "audio.js", "gpu.js", "ys-gz.wasm", "src/prelude.ys", "src/driver.ys",
                  "game/main.ys", "game/src/util.ys", "game/plugins/trail/05-trail.ys", "game/sources.json", "game/assets/sub/a.png", "game/data.json", "_headers"] {
            assert!(out.join(f).is_file(), "missing {f}");
        }
        if crate::ys::Ys::open_runtime(crate::ys::Runtime::Libys).is_ok() {
            let clj = fs::read_to_string(out.join("src/prelude.clj")).unwrap();
            assert!(clj.starts_with(";; gay-engine-clj "), "{}", &clj[..80]);
        }
        let names: Vec<String> = serde_json::from_str(&fs::read_to_string(out.join("game/sources.json")).unwrap()).unwrap();
        assert_eq!(names, ["plugins/trail/05-trail.ys", "src/util.ys", "plugins/trail/plugin.yaml"]);
        assert!(out.join("game/plugins/trail/plugin.yaml").is_file());
        assert!(!out.join("game/saves").exists());
        let data: serde_json::Value = serde_json::from_str(&fs::read_to_string(out.join("game/data.json")).unwrap()).unwrap();
        assert_eq!(data["level"]["n"], 1);
        let scenes: serde_json::Value = serde_json::from_str(&fs::read_to_string(out.join("game/scenes.json")).unwrap()).unwrap();
        assert_eq!(scenes["scenes"]["start"]["entities"][0]["id"], "hero");
        assert_eq!(scenes["prefabs"], serde_json::json!({}));
        assert_eq!(scenes["input"]["actions"]["jump"], serde_json::json!(["space", "pad-a"]));
        let html = fs::read_to_string(out.join("index.html")).unwrap();
        assert!(html.contains(r#"<meta name="ysweb-game" content="game/">"#));
        // --wasm makes it a ys.wasm export.
        assert!(html.contains(r#"<meta name="ysweb-runtime" content="libys">"#));
        // A second bundle into the same, now non-empty, folder is refused.
        assert!(run(args(&[g.to_str().unwrap(), "--web", "--out", out.to_str().unwrap(), "--wasm", wasm.to_str().unwrap()])).is_err());
        let _ = fs::remove_dir_all(&out);
    }

    #[test]
    fn bundles_run_on_ysc_without_libys() {
        // Desktop: the binary alone (ysc is in it), no lib/ and no runtime file.
        let g = sample_game("ysc-desktop");
        let out = tmp("ysc-desktop-out");
        crate::ys::with_runtime(crate::ys::Runtime::Ysc, || run(args(&[g.to_str().unwrap(), "--out", out.to_str().unwrap()]))).unwrap();
        assert!(out.join("game/main.ys").is_file());
        assert!(!out.join("lib").exists() && !out.join("runtime").exists());
        assert!(!fs::read_to_string(out.join("README.txt")).unwrap().contains("libys"));
        // Both notices files, from the same data.
        assert_eq!(fs::read_to_string(out.join("THIRD_PARTY_NOTICES.txt")).unwrap(), crate::licenses::NOTICES);
        assert_eq!(fs::read_to_string(out.join("THIRD_PARTY_NOTICES.yaml")).unwrap(), crate::licenses::NOTICES_YAML);
        let _ = fs::remove_dir_all(&out);
        // Web: the engine's module (ysc in it) and no ys.wasm, when it is built.
        if find_engine_pkg().is_none() {
            eprintln!("web/engine/pkg not built; skipping the web half");
            return;
        }
        let out = tmp("ysc-web-out");
        crate::ys::with_runtime(crate::ys::Runtime::Ysc, || {
            run(args(&[g.to_str().unwrap(), "--web", "--out", out.to_str().unwrap()]))
        })
        .unwrap();
        assert!(out.join("engine/pkg/gay_engine_web_bg.wasm").is_file());
        assert!(out.join("wasm.js").is_file());
        assert!(!out.join("ys-gz.wasm").exists() && !out.join("src/prelude.clj").exists());
        assert_eq!(fs::read_to_string(out.join("THIRD_PARTY_NOTICES.txt")).unwrap(), crate::licenses::WEB_NOTICES);
        assert_eq!(fs::read_to_string(out.join("THIRD_PARTY_NOTICES.yaml")).unwrap(), crate::licenses::WEB_NOTICES_YAML);
        let html = fs::read_to_string(out.join("index.html")).unwrap();
        assert!(!html.contains("ysweb-wasm") && !html.contains("ysweb-runtime"), "{html}");
        let _ = fs::remove_dir_all(&out);
        let _ = fs::remove_dir_all(&g);
    }

    #[test]
    fn what_a_game_uses() {
        let g = sample_game("uses");
        let scenes = |g: &Path| crate::scenes::Scenes::read(&crate::platform::Native, g).unwrap();
        assert_eq!(Uses::of(&g, &scenes(&g)).unwrap(), Uses::default());
        // Comments and longer names don't count.
        fs::write(g.join("main.ys"), "!YS-v0\n# phys-world and \"physics\"\ndefn my-phys-x(): 1 # phys-world\n").unwrap();
        assert_eq!(Uses::of(&g, &scenes(&g)).unwrap(), Uses::default());
        // Shaders need nothing optional: the engine's module draws them.
        fs::write(g.join("src/fx.ys"), "!YS-v0\ndefshader glow(uv color): color\n").unwrap();
        assert_eq!(Uses::of(&g, &scenes(&g)).unwrap(), Uses::default());
        fs::write(g.join("main.ys"), "!YS-v0\ndefn init(): phys-world({})\n").unwrap();
        assert!(Uses::of(&g, &scenes(&g)).unwrap().physics);
        fs::write(g.join("main.ys"), "!YS-v0\ndefn push(): hash-map(\"physics\" \"push\")\n").unwrap();
        assert!(Uses::of(&g, &scenes(&g)).unwrap().physics);
        // A scene entity with a body is physics too (scene-load adds it).
        fs::write(g.join("main.ys"), "!YS-v0\n").unwrap();
        // Removing a prefab's body (format 2) is no body.
        fs::create_dir_all(g.join("scenes")).unwrap();
        fs::write(g.join("scenes/nobody.yaml"), "format: 2\nentities:\n- {id: a, body: {$delete: true}}\n").unwrap();
        assert_eq!(Uses::of(&g, &scenes(&g)).unwrap(), Uses::default());
        fs::create_dir_all(g.join("prefabs")).unwrap();
        fs::write(g.join("prefabs/ball.yaml"), "body: {shape: ball}\n").unwrap();
        assert!(Uses::of(&g, &scenes(&g)).unwrap().physics);
        // The real games.
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("games");
        for (game, physics) in [("glow", false), ("tumble", true), ("dominoes", true), ("pong", false)] {
            let d = root.join(game);
            assert_eq!(Uses::of(&d, &scenes(&d)).unwrap(), Uses { physics }, "{game}");
        }
        let _ = fs::remove_dir_all(&g);
    }

    #[test]
    fn missing_packages_refuse_the_web_export() {
        let physics = Uses { physics: true };
        let e = check_packages("g", &physics, false, false).unwrap_err().to_string();
        assert!(e.contains("physics") && e.contains("scripts/build-web.sh"), "{e}");
        assert!(check_packages("g", &physics, true, false).is_ok());
        assert!(check_packages("g", &physics, false, true).is_ok());
        assert!(check_packages("g", &Uses::default(), false, false).is_ok());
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
                  &format!("{top}/game/data/level.json"), &format!("{top}/game/input.yaml"), &format!("{top}/README.txt"),
                  &format!("{top}/runtime")] {
            assert!(names.iter().any(|x| x == n), "missing {n} in {names:?}");
        }
        assert!(!names.iter().any(|n| n.contains("/saves/") || n.contains("/user/") || n.contains(".hidden")), "{names:?}");
        let exe = std::env::current_exe().unwrap();
        let exe_entry = format!("{top}/{}", exe.file_name().unwrap().to_str().unwrap());
        assert_eq!(z.by_name(&exe_entry).unwrap().unix_mode().map(|m| m & 0o777), Some(0o755));
        let _ = fs::remove_file(&out);
    }

    /// Every module a shipped file imports by a relative path ships too
    /// (frames.js was left out once, and every web export stopped at
    /// "loading…"). The wasm packages come from their own folders.
    #[test]
    fn web_files_ship_what_they_import() {
        let shipped: Vec<&str> = WEB_FILES.iter().map(|(n, _)| *n).collect();
        for (file, text) in WEB_FILES {
            for quote in ['\'', '"'] {
                for pat in [format!("from {quote}./"), format!("import({quote}./")] {
                    for (i, _) in text.match_indices(&pat) {
                        let rest = &text[i + pat.len()..];
                        let Some(end) = rest.find(quote) else { continue };
                        let dep = &rest[..end];
                        if dep.contains("/pkg/") { continue }
                        assert!(shipped.contains(&dep), "{file} imports ./{dep}, which WEB_FILES doesn't ship");
                    }
                }
            }
        }
    }

    #[test]
    fn ignore_matches_like_gitignore() {
        let ig = Ignore::parse("# c\ntests/\n/demos\n*.aseprite\nassets/gen/**\n!keep.aseprite\nsrc/*/old\n");
        let m = |p: &str, d: bool| ig.matches(Path::new(p), d).is_some();
        assert!(m("tests", true) && !m("tests", false) && m("sub/tests", true));
        assert!(m("demos", true) && !m("sub/demos", true));
        assert!(m("a/b.aseprite", false) && !m("keep.aseprite", false) && !m("b.png", false));
        assert!(m("assets/gen/x.obj", false) && m("assets/gen/deep/x.obj", false) && !m("assets/gen", true));
        assert!(m("src/a/old", true) && !m("src/old", true) && !m("src/a/b/old", true));
        assert_eq!(ig.matches(Path::new("tests"), true), Some(0));
        assert!(Ignore::default().matches(Path::new("tests"), true).is_none());
    }

    #[test]
    fn ignore_edge_cases_like_gitignore() {
        let m = |rules: &str, p: &str, d: bool| Ignore::parse(rules).matches(Path::new(p), d).is_some();
        // Negation: the last matching line wins, either way.
        assert!(!m("*.ys\n!keep.ys", "src/keep.ys", false) && m("*.ys\n!keep.ys", "src/a.ys", false));
        assert!(m("*.ys\n!keep.ys\nkeep.ys", "keep.ys", false));
        assert!(!m("!tests/", "tests", true));
        // Anchors: a leading or middle slash ties it to the game folder.
        assert!(m("/notes.md", "notes.md", false) && !m("/notes.md", "docs/notes.md", false));
        assert!(m("notes.md", "docs/notes.md", false));
        assert!(m("docs/raw", "docs/raw", true) && !m("docs/raw", "x/docs/raw", true));
        // `**`: leading (any depth), middle (zero or more folders), trailing (inside only).
        assert!(m("**/raw", "raw", true) && m("**/raw", "a/b/raw", false));
        assert!(m("a/**/b", "a/b", false) && m("a/**/b", "a/x/y/b", false) && !m("a/**/b", "x/a/b", false));
        assert!(m("a/**", "a/x", false) && !m("a/**", "a", true));
        // `*` never crosses a slash.
        assert!(m("src/*.ys", "src/a.ys", false) && !m("src/*.ys", "src/sub/a.ys", false));
        // Trailing slash: folders only; without one, either.
        assert!(!m("build/", "build", false) && m("build", "build", false) && m("build", "build", true));
        // Classes and `?`.
        assert!(m("v[0-9].png", "v3.png", false) && !m("v[!0-9].png", "v3.png", false) && m("?.txt", "a.txt", false));
        // Escapes: `\#`, `\!`, `\*`, and a kept trailing space.
        assert!(m("\\#notes", "#notes", false) && m("\\!wow", "!wow", false));
        assert!(m("a\\*b", "a*b", false) && !m("a\\*b", "axb", false));
        assert!(m("odd\\ ", "odd ", false) && !m("odd\\ ", "odd", false) && m("plain   ", "plain", false));
        // Comments, blank lines and CRLF.
        assert!(Ignore::parse("# tests/\n\n   \n").rules.is_empty());
        assert!(m("tests/\r\n", "tests", true));
    }

    #[test]
    fn web_export_honours_bundle_ignore() {
        let _guard = crate::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        if find_engine_pkg().is_none() {
            eprintln!("web/engine/pkg not built; skipping");
            return;
        }
        let g = sample_game("ignore-web");
        fs::write(g.join("src/debug.ys"), "!ys-0\n").unwrap();
        fs::write(g.join("data/secret.json"), r#"{"n": 2}"#).unwrap();
        fs::write(g.join("assets/sub/big.psd"), "x").unwrap();
        fs::create_dir_all(g.join("tests")).unwrap();
        fs::write(g.join("tests/a.ys"), "x").unwrap();
        fs::write(g.join(IGNORE_FILE), "tests/\nsrc/debug.ys\ndata/secret.json\n*.psd\n").unwrap();
        let out = tmp("ignore-web-out");
        run(args(&[g.to_str().unwrap(), "--web", "--out", out.to_str().unwrap()])).unwrap();
        let names = crate::load::trusted_json(&fs::read_to_string(out.join("game/sources.json")).unwrap()).unwrap();
        assert!(names.as_array().unwrap().contains(&"src/util.ys".into()) && !names.to_string().contains("debug"), "{names}");
        assert!(!out.join("game/src/debug.ys").exists() && !out.join("game/assets/sub/big.psd").exists());
        assert!(out.join("game/assets/sub/a.png").is_file());
        let data = crate::load::trusted_json(&fs::read_to_string(out.join("game/data.json")).unwrap()).unwrap();
        assert_eq!(data["level"]["n"], 1);
        assert!(data.get("secret").is_none(), "{data}");
        let _ = fs::remove_dir_all(&out);
    }

    #[test]
    fn ignoring_main_ys_is_an_error() {
        let g = sample_game("ignore-main");
        fs::write(g.join(IGNORE_FILE), "*.ys\n").unwrap();
        let e = run(args(&[g.to_str().unwrap(), "--out", tmp("ignore-main-out").to_str().unwrap()])).unwrap_err();
        assert!(e.to_string().contains("main.ys"), "{e}");
    }

    #[test]
    fn ignore_leaves_files_out_and_counts_them() {
        let g = sample_game("ignore");
        fs::create_dir_all(g.join("tests/deep")).unwrap();
        fs::write(g.join("tests/a.ys"), "x").unwrap();
        fs::write(g.join("tests/deep/b.ys"), "x").unwrap();
        fs::write(g.join("assets/sub/big.psd"), "x").unwrap();
        fs::write(g.join(IGNORE_FILE), "tests/\n*.psd\nnothing-here\n").unwrap();
        let out = tmp("ignore-out");
        let mut ig = Ignore::load(&g);
        let mut sink = Sink::open(&out).unwrap();
        copy_tree(&g, "game", &mut sink, &|rel| rel != Path::new(IGNORE_FILE), Some((&mut ig, Path::new("")))).unwrap();
        assert!(out.join("game/main.ys").is_file() && out.join("game/assets/sub/a.png").is_file());
        assert!(!out.join("game/tests").exists() && !out.join("game/assets/sub/big.psd").exists());
        assert!(!out.join("game").join(IGNORE_FILE).exists());
        assert_eq!(ig.counts, [2, 1, 0]);
        let summary = ig.summary();
        assert_eq!(summary[0], "  bundle.ignore: tests/ removed 2 files");
        assert!(summary[1].ends_with("*.psd removed 1 file"), "{}", summary[1]);
        assert!(summary[2].ends_with("removed 0 files"));
    }

    #[test]
    fn desktop_bundle_honours_bundle_ignore() {
        let g = sample_game("ignore-desktop");
        fs::create_dir_all(g.join("tests")).unwrap();
        fs::write(g.join("tests/a.ys"), "x").unwrap();
        fs::write(g.join(IGNORE_FILE), "tests/\n").unwrap();
        let out = tmp("ignore-desktop-out");
        run(args(&[g.to_str().unwrap(), "--out", out.to_str().unwrap()])).unwrap();
        assert!(out.join("game/main.ys").is_file() && !out.join("game/tests").exists());
    }
}
