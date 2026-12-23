//! `gay bundle`: package one game so it runs without the repo.
//!
//!   gay bundle <game-dir> --out DIR|FILE.zip [--engine FILE]
//!   gay bundle <game-dir> --web --out DIR|FILE.zip [--allow-missing]
//!   gay bundle <game-dir> --out FILE.gay [--sign]
//!
//! The game's `bundle.ignore` (gitignore syntax, see [`Ignore`]) leaves files out
//! of both; the summary says how many each line removed.
//!
//! The desktop bundle holds this binary and the game in `game/`. Started with
//! no arguments, the binary runs `game/` next to it (see [`bundled_game`]),
//! so the bundle starts with a double click. Games run on ysc, which is in
//! the binary. `--engine FILE` ships another gay-engine binary of the same
//! version instead (see [`Engine`]): the release build for another system,
//! or one built against an older glibc, so a Linux bundle starts on SteamOS
//! and older distributions.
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
//! anyway.
//!
//! A game package (`--out FILE.gay`, see [`game_pack`]) is the game alone, no
//! engine: one `.gay` with `kind: game` in its index, for a launcher to
//! download and run (docs/sharing.md, "Game packages").

use anyhow::{bail, Context, Result};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

const PLAY_HTML: &str = include_str!("../../../web/play.html");
const FRAME_HTML: &str = include_str!("../../../web/frame.html");
/// The scripts the player page loads, by their published names.
const WEB_FILES: &[(&str, &str)] = &[
    ("play.js", include_str!("../../../web/play.js")),
    ("core-game.js", include_str!("../../../web/core-game.js")),
    ("engine.js", include_str!("../../../web/engine.js")),
    ("host.js", include_str!("../../../web/host.js")),
    ("windows.js", include_str!("../../../web/windows.js")),
    ("window-store.js", include_str!("../../../web/window-store.js")),
    ("frame.js", include_str!("../../../web/frame.js")),
    ("sandbox.js", include_str!("../../../web/sandbox.js")),
    ("audio.js", include_str!("../../../web/audio.js")),
    ("audio-bus.js", include_str!("../../../web/audio-bus.js")),
    ("perf.js", include_str!("../../../web/perf.js")),
    ("gpu.js", include_str!("../../../web/gpu.js")),
    ("ys.js", include_str!("../../../web/ys.js")),
    ("ysc.js", include_str!("../../../web/ysc.js")),
    ("wasm.js", include_str!("../../../web/wasm.js")),
    ("fallback-font.js", include_str!("../../../web/fallback-font.js")),
    ("net.js", include_str!("../../../web/net.js")),
    ("fs.js", include_str!("../../../web/fs.js")),
    ("picked.js", include_str!("../../../web/picked.js")),
    ("report.js", include_str!("../../../web/report.js")),
    ("http.js", include_str!("../../../web/http.js")),
    ("game-packs.js", include_str!("../../../web/game-packs.js")),
    ("pack-store.js", include_str!("../../../web/pack-store.js")),
    ("secrets.js", include_str!("../../../web/secrets.js")),
    ("notify.js", include_str!("../../../web/notify.js")),
    ("video.js", include_str!("../../../web/video.js")),
    ("desk.js", include_str!("../../../web/desk.js")),
    ("vendor/js-yaml.mjs", include_str!("../../../web/vendor/js-yaml.mjs")),
    ("vendor/js-yaml.LICENSE", include_str!("../../../web/vendor/js-yaml.LICENSE")),
];

/// The folder a desktop bundle keeps its game (`game/`) and `name` in:
/// the binary's own folder, or for a macOS app (the binary in
/// `Contents/MacOS`) its `Contents/Resources`, as macOS wants only code
/// in `Contents/MacOS`.
fn bundle_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?.to_path_buf();
    // Resolved on macOS, so a link to the binary, or a path typed in another
    // case on a case-insensitive disk, still finds the app's Contents
    // (resolving on Windows would give \\?\ paths).
    let real = if cfg!(target_os = "macos") { exe.canonicalize().ok() } else { None };
    Some(real.as_deref().and_then(Path::parent).and_then(resources_of).or_else(|| resources_of(&dir)).unwrap_or(dir))
}

/// `Contents/Resources` beside `dir`, when `dir` is a macOS app's `Contents/MacOS`.
fn resources_of(dir: &Path) -> Option<PathBuf> {
    (dir.file_name()? == "MacOS" && dir.parent()?.file_name()? == "Contents").then(|| dir.parent().unwrap().join("Resources"))
}

/// A game folder shipped next to the binary by `bundle`, if there is one.
pub fn bundled_game() -> Option<PathBuf> {
    let dir = bundle_dir()?.join("game");
    dir.join("main.ys").is_file().then_some(dir)
}

/// The name a desktop bundle's game keeps its saves under: its `name` file
/// (the game folder's name when it was bundled), else the bundle folder's
/// name for bundles made before the file existed.
pub fn bundled_name() -> Option<String> {
    let dir = bundle_dir()?;
    let dir = dir.as_path();
    if let Ok(n) = fs::read_to_string(dir.join("name"))
        && !n.trim().is_empty() {
        return Some(n.trim().to_string());
    }
    let dir = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
    // An app's Contents/Resources: the app's name.
    let dir = if dir.file_name()? == "Resources" && dir.parent()?.file_name()? == "Contents" { dir.parent()?.parent()?.with_extension("") } else { dir };
    dir.file_name().and_then(|n| n.to_str()).map(str::to_string)
}

/// Whether `dir` is the game of the bundle this binary is in (started with
/// no arguments, or as `run game` from the bundle's folder).
pub fn is_bundled_game(dir: &Path) -> bool {
    let Some(game) = bundled_game() else { return false };
    let canon = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    canon(dir) == canon(&game)
}

struct Opts {
    game: PathBuf,
    out: PathBuf,
    web: bool,
    allow_missing: bool,
    /// `--engine`: the binary a desktop bundle ships instead of this one.
    engine: Option<PathBuf>,
    /// `--sign` (game packages): signed with the key of the game's `id`'s domain.
    sign: bool,
    /// `--migrates-from V` (with `--sign`): the oldest version whose state
    /// this one takes over while it runs, for its release statement.
    migrates_from: Option<String>,
    /// `--yank V` (with `--sign`): versions the release statement marks yanked.
    yank: Vec<String>,
}

const USAGE: &str = "usage:\n  gay bundle <game-dir> --out DIR|FILE.zip [--engine FILE]\n  gay bundle <game-dir> --web --out DIR|FILE.zip [--allow-missing]\n  gay bundle <game-dir> --out FILE.gay [--sign [--migrates-from V] [--yank V]...]";

fn parse(mut args: impl Iterator<Item = String>) -> Result<Opts> {
    let game = PathBuf::from(args.next().context(USAGE)?);
    let (mut out, mut web, mut allow_missing, mut engine, mut sign) = (None, false, false, None, false);
    let (mut migrates_from, mut yank) = (None, Vec::new());
    while let Some(flag) = args.next() {
        let mut val = || args.next().map(PathBuf::from).with_context(|| format!("{flag} needs a value"));
        match flag.as_str() {
            "--out" => out = Some(val()?),
            "--web" => web = true,
            "--libys" | "--wasm" => bail!("bundle {flag}: libys and ys.wasm were removed in gay-engine 0.3.0; bundles run on ysc, which is in the binary"),
            "--allow-missing" => allow_missing = true,
            "--engine" => engine = Some(val()?),
            "--sign" => sign = true,
            "--migrates-from" => migrates_from = Some(val()?.to_string_lossy().into_owned()),
            "--yank" => yank.push(val()?.to_string_lossy().into_owned()),
            other => bail!("unknown argument {other}\n{USAGE}"),
        }
    }
    let out = out.with_context(|| format!("bundle needs --out\n{USAGE}"))?;
    if web && engine.is_some() {
        bail!("--engine is for desktop bundles; a web export runs in the browser's engine");
    }
    let gay = is_game_pack(&out);
    if gay && (web || engine.is_some() || allow_missing) {
        bail!("--out FILE.gay makes a game package, the game alone: --web, --engine and --allow-missing don't apply");
    }
    if sign && !gay {
        bail!("--sign is for game packages (--out FILE.gay)");
    }
    if !sign && (migrates_from.is_some() || !yank.is_empty()) {
        bail!("--migrates-from and --yank go in the release statement, which --sign writes");
    }
    Ok(Opts { game, out, web, allow_missing, engine, sign, migrates_from, yank })
}

/// `gay bundle`, with `notices` for the bundle's LICENSE.txt and THIRD_PARTY_NOTICES files.
pub fn run(args: impl Iterator<Item = String>, notices: &dyn crate::Notices) -> Result<()> {
    for line in make(args, notices)? {
        println!("{line}");
    }
    Ok(())
}

/// `gay bundle` without printing: what it says of the bundle it made.
pub fn make(args: impl Iterator<Item = String>, notices: &dyn crate::Notices) -> Result<Vec<String>> {
    let o = parse(args)?;
    if !o.game.join("main.ys").is_file() {
        bail!("{} has no main.ys", o.game.display());
    }
    let name = game_name(&o.game);
    if is_game_pack(&o.out) {
        return game_pack(&o, &name).map(|()| Vec::new());
    }
    // Read (and checked) before the output exists, so a wrong --engine leaves nothing behind.
    let engine = match (&o.engine, o.web) {
        (_, true) => None,
        (Some(f), false) => Some(Engine::given(f)?),
        (None, false) => Some(Engine::this()?),
    };
    let mut sink = Sink::open(&o.out)?;
    let mut ignore = Ignore::load(&o.game);
    if ignore.matches(Path::new("main.ys"), false).is_some() {
        bail!("{IGNORE_FILE} leaves out main.ys, so the bundle could not start");
    }
    // What to tell whoever bundles, after the summary.
    let mut notes = Vec::new();
    let built = if o.web {
        // The web export reads the game's sources, scenes and data itself, so
        // it reads them from a copy with bundle.ignore applied: it leaves out
        // the same files as the desktop bundle, .ys files and data included.
        Staged::new(&o.game, &o.out, &mut ignore).and_then(|staged| web(&o, &staged.0, &name, &mut sink, notices))
    } else {
        desktop(&o, &name, engine.as_ref().expect("desktop bundles read their engine"), &mut sink, &mut ignore, &mut notes, notices)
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
    if engine.as_ref().is_some_and(|e| e.os == Os::Mac) {
        notes.push(mac_sign(&o.out, &name));
    }
    let kind = engine.as_ref().map_or("web".to_string(), |e| format!("desktop, {}", e.os.label()));
    let mut said = vec![format!("bundled {name} ({kind}, {n} files) into {}", o.out.display())];
    said.extend(engine.iter().flat_map(Engine::notes));
    said.extend(notes);
    said.extend(ignore.summary());
    Ok(said)
}

fn game_name(dir: &Path) -> String {
    let abs = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
    abs.file_name().and_then(|n| n.to_str()).unwrap_or("game").to_string()
}

//------------------------------------------------------------------ desktop

fn desktop(o: &Opts, name: &str, engine: &Engine, sink: &mut Sink, ignore: &mut Ignore, notes: &mut Vec<String>, notices: &dyn crate::Notices) -> Result<()> {
    let exe_name = engine.file_name.clone();
    // For macOS, an app bundle (Name.app): the program in Contents/MacOS,
    // game/ and name in Contents/Resources (see bundle_dir), as codesign
    // wants only code in Contents/MacOS; the readme and notices stay
    // beside the app.
    let (code, inside) = if engine.os == Os::Mac {
        let (id, title) = mac_identity(&o.game, name, notes);
        sink.file(&format!("{name}.app/Contents/Info.plist"), info_plist(&exe_name, &id, &title).as_bytes(), false)?;
        (format!("{name}.app/Contents/MacOS/"), format!("{name}.app/Contents/Resources/"))
    } else {
        (String::new(), String::new())
    };
    sink.file(&format!("{code}{exe_name}"), &engine.bytes, true)?;

    copy_tree(&o.game, &format!("{inside}game"), sink, &ships, Some((ignore, Path::new(""))))?;
    // The built-in plugins it requires: their code is in the binary, their
    // assets and data files go beside the game (crates/gay-core/src/packs.rs looks there).
    for (name, dir) in gay_core::packs::all(&gay_core::platform::Native, &o.game) {
        if !dir.starts_with(&o.game) {
            copy_tree(&dir, &format!("{inside}game/builtin-plugins/{name}"), sink, &|rel| !rel.starts_with("tests"), None)?;
        }
    }
    // Bundles keep saves under this name in the player's data folder.
    sink.file(&format!("{inside}name"), format!("{name}\n").as_bytes(), false)?;
    let saves = if engine.os == Os::Windows {
        format!("%APPDATA%\\{name}\\saves")
    } else if engine.os == Os::Mac {
        format!("~/Library/Application Support/{name}/saves")
    } else {
        format!("~/.local/share/{name}/saves, or $XDG_DATA_HOME/{name}/saves")
    };
    let (start, exe, game) = if engine.os == Os::Mac {
        (
            format!(
                "Open {name}.app (double-click it). macOS asks before it opens an app from\n\
                 the internet that Apple hasn't checked: if it won't open, choose Open Anyway\n\
                 for it in System Settings, Privacy & Security. If macOS says it is damaged,\n\
                 it was shared without a signature: running\n\
                 xattr -dr com.apple.quarantine {} in Terminal, in this folder,\n\
                 lets it open.\n\
                 It runs the game in {name}.app/Contents/Resources/game/.",
                sh(&format!("{name}.app"))
            ),
            sh(&format!("{name}.app/Contents/MacOS/{exe_name}")),
            sh(&format!("{name}.app/Contents/Resources/game")),
        )
    } else {
        (
            format!("Start {exe_name} (double-click it, or run ./{exe_name} from this folder).\nWith no arguments it runs the game in game/."),
            exe_name.clone(),
            "game".to_string(),
        )
    };
    let readme = format!(
        "{name}, made with GAY Engine\n\n\
         {start} Saves go to your user data\n\
         folder ({saves}), and files the game keeps for you to user/ beside\n\
         saves/; the game prints the exact path when it starts.\n\n\
         {exe} run {game} --record FILE records a session, and\n\
         {exe} replay {game} FILE plays one back.\n\n\
         GAY Engine is under the MIT License (LICENSE.txt). The software it is built\n\
         from is listed, with its licenses, in THIRD_PARTY_NOTICES.txt (and as data in\n         THIRD_PARTY_NOTICES.yaml); sbom.cdx.json lists the game's plugins and the\n         engine's parts as a CycloneDX SBOM.\n"
    );
    sink.file("LICENSE.txt", notices.license().as_bytes(), false)?;
    // This binary's own, or the list of the system a given engine file is for.
    let os = (!engine.own).then_some(match engine.os { Os::Mac => "macos", Os::Windows => "windows", Os::Linux => "linux" });
    let (txt, yaml) = notices.desktop(os);
    sink.file("THIRD_PARTY_NOTICES.txt", txt.as_bytes(), false)?;
    sink.file("THIRD_PARTY_NOTICES.yaml", yaml.as_bytes(), false)?;
    sink.file("sbom.cdx.json", crate::sbom::text(&crate::sbom::game_sbom(&o.game, false, Some(&yaml))?).as_bytes(), false)?;
    sink.file("README.txt", readme.as_bytes(), false)
}

/// A macOS bundle's identifier and name: the game's `app-id` and title, from
/// its config; a made one (as the engine makes it) when that can't be read.
fn mac_identity(game: &Path, name: &str, notes: &mut Vec<String>) -> (String, String) {
    match gay_core::game::Game::read_config(game) {
        Ok(c) => {
            notes.push(format!(
                "  macOS: {name}.app is {} to the system (the game's app-id): its notifications come from it, \
                 and changing it later asks the player to allow them again",
                c.app_id
            ));
            (c.app_id, c.title)
        }
        Err(e) => {
            let id = gay_core::notify::app_id(None, None, name, &mut |_| {});
            notes.push(format!("  macOS: the game's config could not be read ({e:#}), so {name}.app is {id} to the system"));
            (id, name.to_string())
        }
    }
}

/// Sign a macOS app bundle ad hoc where that can be done (bundling into a
/// folder on a Mac), so macOS takes its Info.plist and resources as the
/// app's; say how otherwise.
fn mac_sign(out: &Path, name: &str) -> String {
    let app = out.join(format!("{name}.app"));
    if !app.is_dir() {
        // A zip: the app is in its top folder, named after the zip.
        let top = out.file_stem().and_then(|s| s.to_str()).unwrap_or("game");
        return format!(
            "  macOS: {name}.app in the zip isn't signed, so macOS may call it damaged: bundle into a folder on a Mac \
             (which signs it) and zip that, or unzip it on a Mac, run codesign --force --sign - {} and zip it again \
             (ditto -c -k --keepParent {} {})",
            sh(&format!("{top}/{name}.app")),
            sh(top),
            sh(&format!("{top}.zip"))
        );
    }
    let how = format!("codesign --force --sign - {}", sh(&app.display().to_string()));
    if !cfg!(target_os = "macos") {
        return format!(
            "  macOS: {name}.app isn't signed: on a Mac, run {how} (or sign it with your Developer ID) before sharing it, \
             or macOS may call it damaged"
        );
    }
    match std::process::Command::new("/usr/bin/codesign").args(["--force", "--sign", "-"]).arg(&app).output() {
        Ok(r) if r.status.success() => format!("  macOS: signed {name}.app ad hoc (codesign --sign -); sign it with your Developer ID and notarize it to spare players the Open Anyway step"),
        Ok(r) => format!("  macOS: {how} failed ({}): sign it before sharing it", String::from_utf8_lossy(&r.stderr).trim()),
        Err(e) => format!("  macOS: couldn't run codesign ({e}): run {how} before sharing it"),
    }
}

/// `s` quoted for a POSIX shell, for a command to paste into Terminal.
fn sh(s: &str) -> String {
    // A leading - would be read as an option.
    if s.starts_with('-') {
        return sh(&format!("./{s}"));
    }
    if !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_./".contains(c)) {
        return s.to_string();
    }
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// A macOS app bundle's `Info.plist`.
fn info_plist(exe: &str, id: &str, title: &str) -> String {
    // XML has no place for control characters: they become spaces.
    let x = |s: &str| {
        s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect::<String>().replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
    };
    let (exe, id, title) = (x(exe), x(id), x(title));
    let version = env!("CARGO_PKG_VERSION");
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n<dict>\n\
         \t<key>CFBundleDevelopmentRegion</key>\n\t<string>en</string>\n\
         \t<key>CFBundleDisplayName</key>\n\t<string>{title}</string>\n\
         \t<key>CFBundleExecutable</key>\n\t<string>{exe}</string>\n\
         \t<key>CFBundleIdentifier</key>\n\t<string>{id}</string>\n\
         \t<key>CFBundleInfoDictionaryVersion</key>\n\t<string>6.0</string>\n\
         \t<key>CFBundleName</key>\n\t<string>{title}</string>\n\
         \t<key>CFBundlePackageType</key>\n\t<string>APPL</string>\n\
         \t<key>CFBundleShortVersionString</key>\n\t<string>{version}</string>\n\
         \t<key>CFBundleVersion</key>\n\t<string>{version}</string>\n\
         \t<key>LSMinimumSystemVersion</key>\n\t<string>11.0</string>\n\
         \t<key>NSHighResolutionCapable</key>\n\t<true/>\n\
         </dict>\n</plist>\n"
    )
}

/// The system a gay-engine binary runs on, from its first bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Os {
    Linux,
    Windows,
    Mac,
}

impl Os {
    /// The system this binary was built for.
    fn this() -> Os {
        if cfg!(windows) {
            Os::Windows
        } else if cfg!(target_os = "macos") {
            Os::Mac
        } else {
            Os::Linux
        }
    }

    /// An ELF, PE or Mach-O executable's system; None for anything else.
    fn of(bytes: &[u8]) -> Option<Os> {
        const MACH_O: [[u8; 4]; 4] = [[0xcf, 0xfa, 0xed, 0xfe], [0xfe, 0xed, 0xfa, 0xcf], [0xca, 0xfe, 0xba, 0xbe], [0xbe, 0xba, 0xfe, 0xca]];
        if bytes.starts_with(b"\x7fELF") {
            Some(Os::Linux)
        } else if bytes.starts_with(b"MZ") {
            Some(Os::Windows)
        } else if MACH_O.iter().any(|m| bytes.starts_with(m)) {
            Some(Os::Mac)
        } else {
            None
        }
    }

    fn label(self) -> &'static str {
        match self {
            Os::Linux => "Linux",
            Os::Windows => "Windows",
            Os::Mac => "macOS",
        }
    }
}

/// The newest glibc the Linux engine build shipped with a bundle can start
/// on everywhere the project supports: the release workflow builds on
/// ubuntu-latest (24.04; raise this when it moves). A binary that needs more is worth a note.
const RELEASE_GLIBC: (u32, u32) = (2, 39);

/// The gay-engine binary a desktop bundle ships: this one, or `--engine FILE`.
struct Engine {
    /// Its name in the bundle (the file's own name).
    file_name: String,
    bytes: Vec<u8>,
    os: Os,
    /// This binary itself, not `--engine FILE`: its notices are this build's own.
    own: bool,
    /// Why its version could not be checked (it does not run here).
    unchecked: Option<String>,
}

impl Engine {
    fn this() -> Result<Engine> {
        let exe = std::env::current_exe().context("finding the gay-engine binary")?;
        let bytes = fs::read(&exe).with_context(|| format!("reading {}", exe.display()))?;
        let file_name = exe.file_name().and_then(|n| n.to_str()).unwrap_or("gay").to_string();
        Ok(Engine { file_name, bytes, os: Os::this(), own: true, unchecked: None })
    }

    /// `--engine FILE`: a gay-engine binary of this version, for any system.
    /// One that runs here must say so with `--version`; one that does not
    /// (another system's) is taken with a note, as nothing here can ask it.
    fn given(path: &Path) -> Result<Engine> {
        let bytes = fs::read(path).with_context(|| format!("--engine: reading {}", path.display()))?;
        let os = Os::of(&bytes).with_context(|| format!("--engine: {} is not a program (not an ELF, PE or Mach-O executable)", path.display()))?;
        let file_name = path.file_name().and_then(|n| n.to_str()).context("--engine needs a file name")?.to_string();
        // A bare file name would be looked up on the PATH: run the file that was read.
        let run = if path.components().count() == 1 { Path::new(".").join(path) } else { path.to_path_buf() };
        let unchecked = match std::process::Command::new(&run).arg("--version").output() {
            Ok(out) if out.status.success() => {
                check_version(&String::from_utf8_lossy(&out.stdout), path)?;
                None
            }
            Ok(out) => bail!("--engine: {} --version failed: {}", path.display(), String::from_utf8_lossy(&out.stderr).trim()),
            Err(e) => Some(e.to_string()),
        };
        Ok(Engine { file_name, bytes, os, own: false, unchecked })
    }

    /// What to tell whoever bundles about the binary shipped.
    fn notes(&self) -> Vec<String> {
        let mut notes = Vec::new();
        if let Some(why) = &self.unchecked {
            notes.push(format!(
                "  engine: {} is a {} program that does not run here ({why}), so its version was not checked: \
                 it must be gay-engine {}, as the game's prelude and built-in plugins come from this one",
                self.file_name, self.os.label(), env!("CARGO_PKG_VERSION")
            ));
        }
        if self.os == Os::Linux
            && let Some(v) = glibc_needed(&self.bytes) {
            notes.push(format!("  engine: needs glibc {}.{} or newer", v.0, v.1));
            if v > RELEASE_GLIBC {
                notes.push(format!(
                    "  engine: newer than the release build's glibc {}.{}: Linux systems with an older glibc can't \
                     start it; bundle with --engine and the release binary to reach them (docs/sharing.md)",
                    RELEASE_GLIBC.0, RELEASE_GLIBC.1
                ));
            }
        }
        notes
    }
}

/// Refuse a `--version` answer from anything but this version of gay-engine.
fn check_version(answer: &str, path: &Path) -> Result<()> {
    let mine = env!("CARGO_PKG_VERSION");
    let theirs = answer.strip_prefix("gay-engine ").and_then(|r| r.split_whitespace().next());
    match theirs {
        Some(v) if v == mine => Ok(()),
        Some(v) => bail!(
            "--engine: {} is gay-engine {v}, this is {mine}: bundle with that version's own binary (the game's prelude \
             and built-in plugins come from the binary that bundles)",
            path.display()
        ),
        None => bail!("--engine: {} is not gay-engine (its --version says {:?})", path.display(), answer.trim()),
    }
}

/// The newest glibc symbol version an ELF binary names (`GLIBC_2.34`, ...),
/// which is the oldest glibc it starts with.
fn glibc_needed(elf: &[u8]) -> Option<(u32, u32)> {
    const TAG: &[u8] = b"GLIBC_2.";
    let mut best = None;
    let mut i = 0;
    while let Some(at) = elf[i..].windows(TAG.len()).position(|w| w == TAG) {
        let start = i + at + TAG.len();
        let digits = elf[start..].iter().take_while(|b| b.is_ascii_digit()).count();
        // A version name ends with its NUL (GLIBC_2.3.4 ends after the 3 here; fine, the minor is what counts).
        if digits > 0 && digits <= 3
            && let Ok(minor) = std::str::from_utf8(&elf[start..start + digits]).unwrap_or("").parse::<u32>()
            && matches!(elf.get(start + digits), Some(0) | Some(b'.')) {
            best = best.max(Some((2, minor)));
        }
        i = start;
    }
    best
}

/// Which of the game folder's files a bundle takes before bundle.ignore:
/// save slots and user:// files belong to whoever plays, so not the
/// author's, and bundle.ignore is for the author too.
fn ships(rel: &Path) -> bool {
    rel != Path::new(IGNORE_FILE) && !["saves", "user"].iter().any(|d| rel.starts_with(d))
}

//------------------------------------------------------------- game package

/// Does `--out` name a game package (`FILE.gay`)?
fn is_game_pack(out: &Path) -> bool {
    out.extension().is_some_and(|e| e.eq_ignore_ascii_case("gay"))
}

/// The config keys a game package's index copies, for a launcher to show
/// before it runs anything: a preview only, since the index is outside the
/// hash and the signature. What the game may do is what it asks for when it
/// runs.
const PREVIEW_KEYS: &[&str] = &["id", "title", "about", "version", "engine", "requires"];

/// What a game will ask its sandbox for, from its config, for a launcher to
/// show (and suggest `--allow` words from) before it runs it: `{"http"
/// [hosts] "net" true}`, the hosts its config `http` and `servers` name and
/// whether it plays online through a `relay`. A preview like the rest: the
/// sandbox enforces what the launcher allows, whatever this says. None for
/// a game that wants neither.
pub(crate) fn wants(config: &gay_core::game::Config) -> Option<serde_json::Value> {
    let mut w = serde_json::Map::new();
    if !config.http.is_empty() {
        w.insert("http".into(), serde_json::json!(config.http));
    }
    if config.relay.is_some() {
        w.insert("net".into(), serde_json::Value::Bool(true));
    }
    (!w.is_empty()).then_some(serde_json::Value::Object(w))
}

/// `gay bundle <game> --out FILE.gay [--sign]`: the game alone, as one
/// `.gay`: what a desktop bundle puts in `game/` (bundle.ignore applied,
/// the assets of the built-in plugins it requires in `builtin-plugins/`),
/// an index that says `kind: game` with [`PREVIEW_KEYS`] from its config
/// under `game:`, and with `--sign` a signature by the key of its `id`'s
/// domain, as `gay pkg pack --sign` signs a plugin.
fn game_pack(o: &Opts, name: &str) -> Result<()> {
    let p = game_package(&o.game, &o.out, name, o.sign)?;
    let signed = if p.signed { ", signed" } else { "" };
    println!("packed the game {} into {} ({} files{signed}, hash {})", p.name, o.out.display(), p.files, p.hash);
    for line in &p.notes {
        println!("{line}");
    }
    if o.sign {
        let (config, raw) = gay_core::game::Game::read_raw_config(&o.game).context("reading the game's config")?;
        let at = crate::release_file::write(&o.out, &p, &config, &crate::release_file::Extra { shared: raw.get("shared").cloned(), migrates_from: o.migrates_from.clone(), yank: o.yank.clone() })?;
        println!("wrote its release statement to {} (publish it as {})", at.0.display(), at.1);
    }
    Ok(())
}

/// A game package written by [`game_package`].
pub struct GamePackage {
    pub name: String,
    pub version: Option<String>,
    pub files: usize,
    pub size: usize,
    pub hash: String,
    pub signed: bool,
    /// What to tell the author: no id, what bundle.ignore left out.
    pub notes: Vec<String>,
}

/// Write the game in `game` as a game package at `out` (see [`game_pack`]);
/// `name` is the package's name when the game has no id. The editor's
/// `{"fs" "pkg" "op" "game"}` packs with it too (src/pkg.rs).
pub fn game_package(game: &Path, out: &Path, name: &str, sign: bool) -> Result<GamePackage> {
    let (config, raw) = gay_core::game::Game::read_raw_config(game).context("reading the game's config")?;
    let mut ignore = Ignore::load(game);
    if ignore.matches(Path::new("main.ys"), false).is_some() {
        bail!("{IGNORE_FILE} leaves out main.ys, so the package could not start");
    }
    let staged = Staged::new(game, out, &mut ignore)?;
    let mut files = crate::pkg::read_tree(&staged.0)?;
    for (plugin, dir) in gay_core::packs::all(&gay_core::platform::Native, game) {
        if !dir.starts_with(game) {
            for (p, b) in crate::pkg::read_tree(&dir)? {
                if !p.starts_with("tests/") {
                    files.push((format!("builtin-plugins/{plugin}/{p}"), b));
                }
            }
        }
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    let pack_name = config.id.as_deref().map_or(name, gay_formats::plugin_manifest::short_name).to_string();
    let top = match &config.version {
        Some(v) => format!("{pack_name}-{v}"),
        None => pack_name.clone(),
    };
    if !top.chars().all(|c| c.is_ascii_alphanumeric() || "-_.+".contains(c)) {
        bail!("{top:?} can't be the package's file name: give the game an id (<domain>/<name>) and a version of letters, digits, . - and _");
    }
    let mut index = gay_formats::package::index(&pack_name, config.version.as_deref(), Some(gay_formats::package::GAME_KIND), &files);
    let mut preview: serde_json::Map<String, serde_json::Value> =
        PREVIEW_KEYS.iter().filter_map(|k| raw.get(*k).filter(|v| !v.is_null()).map(|v| (k.to_string(), v.clone()))).collect();
    if let Some(w) = wants(&config) {
        preview.insert("wants".into(), w);
    }
    if !preview.is_empty() {
        index["game"] = serde_json::Value::Object(preview);
    }
    let hash = gay_formats::package::tree_hash(&files);
    let signature = if sign {
        let id = config.id.as_deref().context("--sign needs the game's id: add id: <your domain>/<name> to its config (docs/sharing.md, \"Game packages\")")?;
        let version = config.version.as_deref().context("--sign needs the game's version: add version: \"1.0.0\" to its config")?;
        Some(crate::pkg::signature_for(&pack_name, Some(&serde_json::json!({"id": id})), Some(version), &hash)?)
    } else {
        None
    };
    let bytes = crate::pkg::gay_archive(&top, &files, &crate::pkg::index_yaml(&index), signature.as_deref())?;
    drop(staged);
    if let Some(dir) = out.parent().filter(|d| !d.as_os_str().is_empty()) {
        fs::create_dir_all(dir).with_context(|| format!("making {}", dir.display()))?;
    }
    fs::write(out, &bytes).with_context(|| format!("writing {}", out.display()))?;
    let mut notes = Vec::new();
    if config.id.is_none() {
        notes.push("  no id in its config: launchers see it as unsigned, and its saves start again with each new version".to_string());
    }
    notes.extend(ignore.summary());
    Ok(GamePackage { name: pack_name, version: config.version.clone(), files: files.len(), size: bytes.len(), hash, signed: signature.is_some(), notes })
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
fn web(o: &Opts, game: &Path, name: &str, sink: &mut Sink, notices: &dyn crate::Notices) -> Result<()> {
    // Check the wasm packages before anything else, so a game that needs one
    // that is not built fails at once instead of exporting a page that can't
    // draw or stops at its first physics call. The engine's module draws
    // every game (its wgpu renderer; the page has no other), and on ysc runs
    // it too.
    let (engine_pkg, physics_pkg) = match find_engine_pkg() {
        Some(e) => (e, find_physics_pkg()),
        // Not in a checkout: the packages of this engine's release (cached).
        None => match crate::web_pkgs::fetch(gay_formats::version::VERSION) {
            Ok(p) => (p.engine, Some(p.physics)),
            Err(e) => bail!("web/engine/pkg is not built: run scripts/build-web.sh (every web export needs it to draw)\n{e:#}"),
        },
    };
    let scenes = gay_core::scenes::Scenes::read(&gay_core::platform::Native, game)?;
    let uses = Uses::of(game, &scenes)?;
    check_packages(name, &uses, physics_pkg.is_some(), o.allow_missing)?;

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
    let metas = format!(
        "<meta name=\"ysweb-root\" content=\"./\">\n\
         <meta name=\"ysweb-game\" content=\"game/\">\n\
         <meta name=\"ysweb-game-name\" content=\"{}\">\n",
        html_escape(name)
    );
    let html = PLAY_HTML
        .replacen("<title>GAY Engine</title>", &format!("{metas}<title>{}</title>", html_escape(name)), 1);
    sink.file("index.html", html.as_bytes(), false)?;
    // A game it opens in a window (`launch`) runs in this page, in a sandboxed frame (docs/frame.md).
    let frame = FRAME_HTML.replacen("<title>GAY Engine</title>", "<meta name=\"ysweb-root\" content=\"./\">\n<title>GAY Engine</title>", 1);
    sink.file("frame.html", frame.as_bytes(), false)?;
    for (file, text) in WEB_FILES {
        sink.file(file, text.as_bytes(), false)?;
    }
    sink.file("src/prelude.ys", gay_core::game::PRELUDE.as_bytes(), false)?;
    sink.file("src/driver.ys", gay_core::game::DRIVER.as_bytes(), false)?;

    sink.file("game/main.ys", &fs::read(game.join("main.ys"))?, false)?;
    // src/*.ys and plugins/<name>/*.ys load before main.ys; the browser
    // can't list a folder, so sources.json says which, in load order, and
    // then the plugins' manifests (plugins/<name>/plugin.yaml).
    // The built-in plugins it requires (src/game/ game_texts) come in
    // among them as plugins/<name>/<file>, their manifests after the
    // plugins'.
    let mut names = Vec::new();
    let (texts, packages) = gay_core::game::game_texts(&gay_core::platform::Native, game)?;
    for (name, text) in texts.iter().filter(|(n, _)| n != "main.ys") {
        sink.file(&format!("game/{name}"), text.as_bytes(), false)?;
        names.push(name.clone());
    }
    for p in gay_core::game::plugin_manifests(&gay_core::platform::Native, game) {
        let rel = p.strip_prefix(game).unwrap_or(&p);
        let name = rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
        sink.file(&format!("game/{name}"), &fs::read(&p)?, false)?;
        names.push(name);
    }
    for (p, f, t) in gay_core::game::PACKAGES {
        if *f == gay_formats::plugin_manifest::FILE && packages.iter().any(|w| w == p) {
            let name = format!("plugins/{p}/{f}");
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
    for (name, dir) in gay_core::packs::all(&gay_core::platform::Native, game) {
        let rel = format!("plugins/{name}");
        if dir.join("assets").is_dir() {
            copy_tree(&dir.join("assets"), &format!("game/{rel}/assets"), sink, &|_| true, None)?;
        }
    }
    // The browser can't list a folder, so data/*.json and data/*.yaml go as one data.json,
    // the way web/serve.py serves it.
    let data = gay_core::save::read_data(&gay_core::platform::Native, game)?;
    sink.file("game/data.json", serde_json::to_string(&data)?.as_bytes(), false)?;
    // scenes/, prefabs/, animations/, tilesets/, particles/, vfx/ and input.yaml go the same way, already parsed, as one scenes.json.
    // Always, `{}` when there are none, so the page never asks for a missing file (#502).
    sink.file("game/scenes.json", scenes.0.to_string().as_bytes(), false)?;
    // The rest of the game folder, as a desktop bundle has it, so `fs` reads
    // and lists in the page's in-memory folder see the same files and names
    // (data/x.yaml stays data/x.yaml, decks/*.md and seed/ are there: #495,
    // #508, #466). The page can't list a folder, so files.json lists every
    // one with its size, and the page fetches a file on its first read.
    // Not tests/ or out/, which a game doesn't read while it runs.
    let mut listed = Vec::new();
    for rel in game_files(game)? {
        if ["tests", "out"].iter().any(|d| Path::new(&rel).starts_with(d)) {
            continue;
        }
        if ["data.json", "scenes.json", "sources.json", "files.json"].contains(&rel.as_str()) {
            eprintln!("note: the web export's own game/{rel} takes the place of the game's {rel}, so fs reads of it see that instead");
            continue;
        }
        let bytes = fs::read(game.join(&rel))?;
        let to = format!("game/{rel}");
        if !sink.has(&to) {
            sink.file(&to, &bytes, false)?;
        }
        listed.push(serde_json::json!([rel, bytes.len()]));
    }
    sink.file("game/files.json", serde_json::to_string(&listed)?.as_bytes(), false)?;

    // Netlify and Cloudflare Pages read this; it makes the page cross-origin
    // isolated, which browsers without WebAssembly JSPI need. frame.html runs
    // in a sandboxed frame with an opaque origin, so it loads the engine with CORS and CORP.
    sink.file(
        "_headers",
        b"/*\n  Cross-Origin-Opener-Policy: same-origin\n  Cross-Origin-Embedder-Policy: require-corp\n  Access-Control-Allow-Origin: *\n  Cross-Origin-Resource-Policy: cross-origin\n",
        false,
    )?;
    let readme = format!(
        "{name}, made with GAY Engine: a static web export.\n\n\
         Put this folder on any static web host and open index.html.\n\
         Opening the file straight from disk does not work: it has to be served.\n\
         To try it locally: python3 -m http.server, then http://localhost:8000/\n\n\
         It runs in current browsers; no special headers are needed.\n\n\
         GAY Engine is under the MIT License (LICENSE.txt). The software it is built\n\
         from is listed, with its licenses, in THIRD_PARTY_NOTICES.txt (and as data in\n         THIRD_PARTY_NOTICES.yaml); sbom.cdx.json lists the game's plugins and the\n         engine's parts as a CycloneDX SBOM.\n"
    );
    sink.file("LICENSE.txt", notices.license().as_bytes(), false)?;
    sink.file("sbom.cdx.json", crate::sbom::text(&crate::sbom::game_sbom(game, true, None)?).as_bytes(), false)?;
    let (txt, yaml) = notices.web();
    sink.file("THIRD_PARTY_NOTICES.txt", txt.as_bytes(), false)?;
    sink.file("THIRD_PARTY_NOTICES.yaml", yaml.as_bytes(), false)?;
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
    fn of(game: &Path, scenes: &gay_core::scenes::Scenes) -> Result<Uses> {
        let mut u = Uses::default();
        for p in gay_core::game::sources(&gay_core::platform::Native, game) {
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
    // A test binary can sit deeper than 4 folders under the checkout (cargo 1.100's
    // target/release/build/gay-engine/<hash>/out/), so tests look in the checkout too.
    #[cfg(test)]
    dirs.push(PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")));
    dirs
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

/// Every file of a (staged) game folder, as `/`-separated paths, sorted;
/// dotfiles and dot-folders left out, as copy_tree leaves them out.
fn game_files(game: &Path) -> Result<Vec<String>> {
    let mut out = Vec::new();
    let mut stack = vec![PathBuf::new()];
    while let Some(rel) = stack.pop() {
        let dir = game.join(&rel);
        for e in fs::read_dir(&dir).with_context(|| format!("reading {}", dir.display()))? {
            let e = e?;
            let Some(n) = e.file_name().to_str().map(str::to_string) else { continue };
            if n.starts_with('.') {
                continue;
            }
            let r = rel.join(&n);
            if e.path().is_dir() {
                stack.push(r);
            } else if e.path().is_file() {
                out.push(r.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    out.sort();
    Ok(out)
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
    /// Every path written so far.
    written: std::collections::HashSet<String>,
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
        Ok(Sink { out, count: 0, written: Default::default(), path: path.canonicalize().ok() })
    }

    fn is_output(&self, p: &Path) -> bool {
        self.path.is_some() && p.canonicalize().ok() == self.path
    }

    /// Whether `rel` was written already.
    fn has(&self, rel: &str) -> bool {
        self.written.contains(rel)
    }

    fn file(&mut self, rel: &str, bytes: &[u8], exec: bool) -> Result<()> {
        self.count += 1;
        self.written.insert(rel.to_string());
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
    use crate::Notices as _;
    use crate::test_notices::TestNotices;

    /// A test's file or folder in the temp folder, removed when dropped, passed or failed:
    /// a desktop bundle holds a copy of the test binary (about 1 GB), and each run has its own pid.
    struct Tmp(PathBuf);

    impl std::ops::Deref for Tmp {
        type Target = Path;
        fn deref(&self) -> &Path { &self.0 }
    }

    impl AsRef<Path> for Tmp {
        fn as_ref(&self) -> &Path { &self.0 }
    }

    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
            let _ = fs::remove_file(&self.0);
        }
    }

    fn tmp(name: &str) -> Tmp {
        let p = std::env::temp_dir().join(format!("gay-bundle-{}-{name}", std::process::id()));
        drop(Tmp(p.clone())); // what a killed run left
        Tmp(p)
    }

    fn sample_game(tag: &str) -> Tmp {
        let g = tmp(&format!("{tag}-game"));
        fs::create_dir_all(g.join("assets/sub")).unwrap();
        fs::create_dir_all(g.join("data")).unwrap();
        fs::create_dir_all(g.join("saves")).unwrap();
        // Its plugin loads only because config requires it.
        fs::write(g.join("main.ys"), "!ys-0\ndefn config():: {requires: [trail]}\n").unwrap();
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
        let _guard = gay_core::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let g = sample_game("web");
        fs::create_dir_all(g.join("decks")).unwrap();
        fs::write(g.join("decks/talk.md"), "# Hi\n").unwrap();
        fs::write(g.join("data/ferries.yaml"), "- a\n").unwrap();
        fs::create_dir_all(g.join("tests")).unwrap();
        fs::write(g.join("tests/t.ys"), "!ys-0\n").unwrap();
        let out = tmp("web");
        let made = run(args(&[g.to_str().unwrap(), "--web", "--out", out.to_str().unwrap()]), &TestNotices);
        // Every web export needs the engine's module, which draws it.
        if find_engine_pkg().is_none() {
            let e = made.unwrap_err().to_string();
            assert!(e.contains("web/engine/pkg is not built") && e.contains("scripts/build-web.sh"), "{e}");
            gay_test_skip::skip("web-pkg", &format!("web/engine/pkg not built (scripts/build-web.sh; looked in {:?}): the rest", search_dirs()));
            return;
        }
        made.unwrap();
        for f in ["index.html", "frame.html", "frame.js", "sandbox.js", "windows.js", "play.js", "engine.js", "engine/pkg/gay_engine_web_bg.wasm", "net.js", "vendor/js-yaml.mjs", "audio.js", "gpu.js", "src/prelude.ys", "src/driver.ys",
                  "game/main.ys", "game/src/util.ys", "game/plugins/trail/05-trail.ys", "game/sources.json", "game/assets/sub/a.png", "game/data.json", "_headers"] {
            assert!(out.join(f).is_file(), "missing {f}");
        }
        assert!(!out.join("ys-gz.wasm").exists() && !out.join("src/prelude.clj").exists());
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
        // The rest of the game folder ships as it is, listed with sizes in
        // files.json for the page's in-memory folder (#495, #508, #466):
        // not saves/, user/, tests/ or dotfiles.
        let files: serde_json::Value = serde_json::from_str(&fs::read_to_string(out.join("game/files.json")).unwrap()).unwrap();
        let listed: Vec<&str> = files.as_array().unwrap().iter().map(|f| f[0].as_str().unwrap()).collect();
        assert_eq!(
            listed,
            ["assets/sub/a.png", "data/ferries.yaml", "data/level.json", "decks/talk.md", "input.yaml", "main.ys", "plugins/trail/05-trail.ys",
             "plugins/trail/plugin.yaml", "scenes/start.yaml", "src/util.ys"]
        );
        assert_eq!(files[3], serde_json::json!(["decks/talk.md", 5]));
        assert_eq!(fs::read_to_string(out.join("game/decks/talk.md")).unwrap(), "# Hi\n");
        assert!(out.join("game/data/ferries.yaml").is_file() && out.join("game/scenes/start.yaml").is_file());
        assert!(!out.join("game/tests").exists() && !out.join("game/user").exists() && !out.join("game/.hidden").exists());
        let html = fs::read_to_string(out.join("index.html")).unwrap();
        assert!(html.contains(r#"<meta name="ysweb-game" content="game/">"#));
        assert!(!html.contains("ysweb-wasm") && !html.contains("ysweb-runtime"), "{html}");
        // A second bundle into the same, now non-empty, folder is refused.
        assert!(run(args(&[g.to_str().unwrap(), "--web", "--out", out.to_str().unwrap()]), &TestNotices).is_err());
    }

    /// Where a desktop bundle made by this binary keeps the game: beside
    /// the binary, or in a macOS app's Contents/Resources.
    fn data_dir(g: &Path) -> String {
        if Os::this() == Os::Mac { format!("{}.app/Contents/Resources/", game_name(g)) } else { String::new() }
    }

    /// Where it keeps the binary.
    fn code_dir(g: &Path) -> String {
        if Os::this() == Os::Mac { format!("{}.app/Contents/MacOS/", game_name(g)) } else { String::new() }
    }

    #[test]
    fn mac_apps_keep_the_game_in_resources() {
        let base = tmp("resources-of");
        assert_eq!(resources_of(&base.join("Farm.app/Contents/MacOS")), Some(base.join("Farm.app/Contents/Resources")));
        assert_eq!(resources_of(&base.join("farm")), None);
        assert_eq!(resources_of(&base.join("MacOS")), None);
        assert_eq!(sh("Farm.app/x"), "Farm.app/x");
        assert_eq!(sh("-foo.app"), "./-foo.app");
        assert_eq!(sh("Space Farm's.app"), "'Space Farm'\\''s.app'");
        let plist = info_plist("gay", "dev.example.farm", "Farm\u{1}<b>");
        assert!(plist.contains("<string>Farm &lt;b&gt;</string>") && plist.contains("<string>11.0</string>"), "{plist}");
    }

    #[test]
    fn bundles_run_on_ysc() {
        // Desktop: the binary alone (ysc is in it), no lib/ and no runtime file.
        let g = sample_game("ysc-desktop");
        let out = tmp("ysc-desktop-out");
        run(args(&[g.to_str().unwrap(), "--out", out.to_str().unwrap()]), &TestNotices).unwrap();
        assert!(out.join(data_dir(&g)).join("game/main.ys").is_file());
        assert!(!out.join("lib").exists() && !out.join("runtime").exists());
        assert!(!fs::read_to_string(out.join("README.txt")).unwrap().contains("libys"));
        // Both notices files, from the same data.
        assert_eq!(fs::read_to_string(out.join("THIRD_PARTY_NOTICES.txt")).unwrap(), TestNotices.desktop(None).0);
        assert_eq!(fs::read_to_string(out.join("THIRD_PARTY_NOTICES.yaml")).unwrap(), TestNotices.desktop(None).1);
        assert!(fs::read_to_string(out.join("sbom.cdx.json")).unwrap().contains("\"bomFormat\": \"CycloneDX\""));
        drop(out);
        // Web: the engine's module (ysc in it) and no ys.wasm, when it is built.
        if find_engine_pkg().is_none() {
            gay_test_skip::skip("web-pkg", &format!("web/engine/pkg not built (scripts/build-web.sh; looked in {:?}): the web half", search_dirs()));
            return;
        }
        let out = tmp("ysc-web-out");
        run(args(&[g.to_str().unwrap(), "--web", "--out", out.to_str().unwrap()]), &TestNotices).unwrap();
        assert!(out.join("engine/pkg/gay_engine_web_bg.wasm").is_file());
        assert!(out.join("wasm.js").is_file());
        assert!(!out.join("ys-gz.wasm").exists() && !out.join("src/prelude.clj").exists());
        assert_eq!(fs::read_to_string(out.join("THIRD_PARTY_NOTICES.txt")).unwrap(), TestNotices.web().0);
        assert_eq!(fs::read_to_string(out.join("THIRD_PARTY_NOTICES.yaml")).unwrap(), TestNotices.web().1);
        assert!(fs::read_to_string(out.join("sbom.cdx.json")).unwrap().contains("wasm-bindgen"));
        let html = fs::read_to_string(out.join("index.html")).unwrap();
        assert!(!html.contains("ysweb-wasm") && !html.contains("ysweb-runtime"), "{html}");
    }

    #[test]
    fn what_a_game_uses() {
        let g = sample_game("uses");
        let scenes = |g: &Path| gay_core::scenes::Scenes::read(&gay_core::platform::Native, g).unwrap();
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
        let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).join("examples/games");
        for (game, physics) in [("glow", false), ("tumble", true), ("dominoes", true), ("pong", false)] {
            let d = root.join(game);
            assert_eq!(Uses::of(&d, &scenes(&d)).unwrap(), Uses { physics }, "{game}");
        }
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
        for (tag, out) in [("in-dir", "dist"), ("in-zip", "dist.zip")] {
            let g = sample_game(tag);
            let out = g.join(out);
            run(args(&[g.to_str().unwrap(), "--out", out.to_str().unwrap()]), &TestNotices).unwrap();
            if out.is_dir() {
                assert!(out.join(data_dir(&g)).join("game/main.ys").is_file() && !out.join(data_dir(&g)).join("game/dist").exists());
            } else {
                let z = zip::ZipArchive::new(fs::File::open(&out).unwrap()).unwrap();
                let names: Vec<String> = z.file_names().map(|n| n.unwrap().into_owned()).collect();
                assert!(!names.iter().any(|n| n.ends_with("dist.zip")), "{names:?}");
            }
        }
    }

    #[test]
    fn libys_flags_say_it_is_gone() {
        for flag in ["--libys", "--wasm"] {
            let e = parse(args(&["g", "--out", "o", flag, "f"])).err().unwrap().to_string();
            assert!(e.contains("removed in gay-engine 0.3.0"), "{e}");
        }
    }

    /// The files of a `.gay` as `pkg` reads them: (files, index, signature).
    fn read_gay(path: &Path) -> (gay_formats::package::Files, serde_json::Value, Option<serde_json::Value>) {
        let bytes = fs::read(path).unwrap();
        assert_eq!(gay_formats::load_archive::zip_comment(&bytes).as_deref(), Some(gay_formats::package::GAY_COMMENT));
        let files = gay_formats::package::strip_top(gay_formats::load::load::<gay_formats::load_archive::Files>(bytes.as_slice()).unwrap().0);
        let sig = files.iter().find(|(p, _)| p == gay_formats::package::SIGNATURE).map(|(_, b)| gay_formats::load::trusted_json(std::str::from_utf8(b).unwrap()).unwrap());
        let (files, index) = gay_formats::package::split_meta(files);
        let index = index.unwrap();
        gay_formats::package::check_index(&index, &files).unwrap();
        (files, gay_formats::load::load::<gay_formats::load::Yaml>(std::str::from_utf8(&index).unwrap()).unwrap().0, sig)
    }

    /// `--out FILE.gay`: the game alone (no engine, no saves, user/ or
    /// dotfiles, bundle.ignore applied), `kind: game` and a preview of its
    /// config in the index, the same bytes each time; `--sign` signs it
    /// with its id's key; `pkg add` refuses it.
    #[test]
    fn game_packages() {
        let _guard = gay_core::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let g = sample_game("gay");
        fs::write(g.join("main.ys"), "!ys-0\ndefn config()::\n  title: Farm\n  about: Grow things.\n  id: bogay.dev/farm\n  version: \"1.2.0\"\n  requires: [trail]\n  http: [api.example.com]\n  servers: {hall: \"http://localhost:8787\"}\n  relay: wss://relay.example.org\n").unwrap();
        fs::write(g.join(IGNORE_FILE), "data/\n").unwrap();
        let out = tmp("farm.gay");
        run(args(&[g.to_str().unwrap(), "--out", out.to_str().unwrap()]), &TestNotices).unwrap();
        let (files, index, sig) = read_gay(&out);
        let paths: Vec<&str> = files.iter().map(|(p, _)| p.as_str()).collect();
        assert!(paths.contains(&"main.ys") && paths.contains(&"plugins/trail/plugin.yaml") && paths.contains(&"assets/sub/a.png"), "{paths:?}");
        assert!(!paths.iter().any(|p| p.starts_with("saves/") || p.starts_with("user/") || p.starts_with("data/") || p.starts_with('.') || *p == IGNORE_FILE), "{paths:?}");
        assert_eq!(index["kind"], "game");
        assert_eq!((index["name"].as_str(), index["version"].as_str()), (Some("farm"), Some("1.2.0")));
        assert_eq!(index["game"], serde_json::json!({"id": "bogay.dev/farm", "title": "Farm", "about": "Grow things.", "version": "1.2.0", "requires": ["trail"],
            "wants": {"http": ["api.example.com", "localhost:8787"], "net": true}}));
        assert!(sig.is_none());
        let first = fs::read(&out).unwrap();
        fs::remove_file(&out).unwrap();
        run(args(&[g.to_str().unwrap(), "--out", out.to_str().unwrap()]), &TestNotices).unwrap();
        assert_eq!(fs::read(&out).unwrap(), first, "the same game gives the same bytes");

        let pk = crate::pkg::tests::signing();
        let signed = tmp("farm-signed.gay");
        run(args(&[g.to_str().unwrap(), "--out", signed.to_str().unwrap(), "--sign"]), &TestNotices).unwrap();
        let (files, _, sig) = read_gay(&signed);
        let s = gay_formats::package::signature_from(&sig.unwrap()).unwrap();
        let doc = gay_formats::package::did_document("bogay.dev", &pk);
        gay_formats::package::verify_signature(&s, Some("bogay.dev/farm"), Some("1.2.0"), &gay_formats::package::tree_hash(&files), &doc).unwrap();

        let e = crate::pkg::tests::run(args(&["add", g.to_str().unwrap(), out.to_str().unwrap()])).unwrap_err().to_string();
        assert!(e.contains("a game package"), "{e}");

        // No id: packed, but it can't be signed.
        fs::write(g.join("main.ys"), "!ys-0\ndefn config():: {title: Farm}\n").unwrap();
        let e = run(args(&[g.to_str().unwrap(), "--out", tmp("noid.gay").to_str().unwrap(), "--sign"]), &TestNotices).unwrap_err().to_string();
        assert!(e.contains("--sign needs the game's id"), "{e}");
    }

    #[test]
    fn game_package_flags() {
        let e = parse(args(&["g", "--out", "g.gay", "--web"])).err().unwrap().to_string();
        assert!(e.contains("game package"), "{e}");
        let e = parse(args(&["g", "--out", "g.zip", "--sign"])).err().unwrap().to_string();
        assert!(e.contains("--sign is for game packages"), "{e}");
        assert!(parse(args(&["g", "--out", "g.GAY", "--sign"])).unwrap().sign);
    }

    #[test]
    fn engine_flag_is_for_desktop_bundles() {
        let o = parse(args(&["g", "--out", "o", "--engine", "bin/gay-engine"])).unwrap();
        assert_eq!(o.engine.as_deref(), Some(Path::new("bin/gay-engine")));
        let e = parse(args(&["g", "--web", "--out", "o", "--engine", "x"])).err().unwrap().to_string();
        assert!(e.contains("--engine is for desktop bundles"), "{e}");
    }

    #[test]
    fn engine_system_from_its_first_bytes() {
        assert_eq!(Os::of(b"\x7fELF\x02\x01\x01"), Some(Os::Linux));
        assert_eq!(Os::of(b"MZ\x90\x00"), Some(Os::Windows));
        assert_eq!(Os::of(&[0xcf, 0xfa, 0xed, 0xfe, 7]), Some(Os::Mac));
        assert_eq!(Os::of(&[0xca, 0xfe, 0xba, 0xbe, 0]), Some(Os::Mac));
        assert_eq!(Os::of(b"#!/bin/sh\n"), None);
        assert_eq!(Os::of(b""), None);
    }

    #[test]
    fn glibc_needed_is_the_newest_version_named() {
        let elf = b"\x7fELF..GLIBC_2.2.5\0GLIBC_2.34\0GLIBC_2.39\0GLIBC_2.17\0GLIBC_PRIVATE\0GLIBC_2.x\0";
        assert_eq!(glibc_needed(elf), Some((2, 39)));
        assert_eq!(glibc_needed(b"\x7fELF static, no glibc"), None);
        // Text that only starts like a version is not one.
        assert_eq!(glibc_needed(b"GLIBC_2.31abc GLIBC_2.28\0"), Some((2, 28)));
    }

    #[test]
    fn engine_version_must_match() {
        let p = Path::new("other/gay-engine");
        let mine = env!("CARGO_PKG_VERSION");
        check_version(&format!("gay-engine {mine} (abc1234) (scene/prefab format 2)\n"), p).unwrap();
        let e = check_version("gay-engine 0.0.1 (abc)\n", p).unwrap_err().to_string();
        assert!(e.contains("is gay-engine 0.0.1") && e.contains(mine), "{e}");
        let e = check_version("ls (GNU coreutils) 9.4\n", p).unwrap_err().to_string();
        assert!(e.contains("is not gay-engine"), "{e}");
    }

    #[test]
    fn engine_that_is_not_a_program_is_refused_before_any_output() {
        let g = sample_game("notexe");
        let fake = tmp("fake-engine");
        fs::write(&fake, "#!/bin/sh\necho gay-engine 9.9.9\n").unwrap();
        let out = tmp("notexe-out");
        let e = run(args(&[g.to_str().unwrap(), "--out", out.to_str().unwrap(), "--engine", fake.to_str().unwrap()]), &TestNotices)
            .unwrap_err()
            .to_string();
        assert!(e.contains("is not a program"), "{e}");
        assert!(!out.exists());
    }

    /// `--engine` ships the given binary under its own name, and the README's
    /// saves folder is for the system that binary runs on.
    #[test]
    fn desktop_bundle_with_another_engine() {
        let g = sample_game("engine");
        let dir = tmp("engine-bin");
        fs::create_dir_all(&dir).unwrap();
        // An ELF that does not start (the test binary would not answer --version):
        // it is shipped with a note, as another system's engine is.
        let other = dir.join("deck-engine");
        fs::write(&other, b"\x7fELF\x02\x01\x01 not really GLIBC_2.31\0").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&other, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let engine = Engine::given(&other).unwrap();
        assert_eq!(engine.os, Os::Linux);
        assert!(engine.notes().iter().any(|n| n.contains("needs glibc 2.31")), "{:?}", engine.notes());
        assert!(!engine.notes().iter().any(|n| n.contains("newer than the release")), "{:?}", engine.notes());
        let out = tmp("engine-out");
        run(args(&[g.to_str().unwrap(), "--out", out.to_str().unwrap(), "--engine", other.to_str().unwrap()]), &TestNotices).unwrap();
        assert_eq!(fs::read(out.join("deck-engine")).unwrap(), fs::read(&other).unwrap());
        let readme = fs::read_to_string(out.join("README.txt")).unwrap();
        assert!(readme.contains("Start deck-engine"), "{readme}");
        let mine = std::env::current_exe().unwrap().file_name().unwrap().to_owned();
        assert!(!out.join(&mine).exists());

        // A Windows engine (only its first bytes matter here: it does not run
        // on this system, so it is taken with a note).
        #[cfg(unix)]
        {
            let win = dir.join("gay.exe");
            fs::write(&win, b"MZ\x90\x00not really").unwrap();
            let engine = Engine::given(&win).unwrap();
            assert_eq!(engine.os, Os::Windows);
            assert!(engine.notes().iter().any(|n| n.contains("its version was not checked")), "{:?}", engine.notes());
            let out = tmp("engine-out-win");
            run(args(&[g.to_str().unwrap(), "--out", out.to_str().unwrap(), "--engine", win.to_str().unwrap()]), &TestNotices).unwrap();
            let readme = fs::read_to_string(out.join("README.txt")).unwrap();
            assert!(readme.contains("%APPDATA%") && readme.contains("Start gay.exe"), "{readme}");
            // Its notices are Windows's, not this binary's.
            assert_eq!(fs::read_to_string(out.join("THIRD_PARTY_NOTICES.txt")).unwrap(), TestNotices.desktop(Some("windows")).0);
            assert_eq!(fs::read_to_string(out.join("THIRD_PARTY_NOTICES.yaml")).unwrap(), TestNotices.desktop(Some("windows")).1);
            // And so is its SBOM: the same target and crates.
            let bom: serde_json::Value = serde_json::from_str(&fs::read_to_string(out.join("sbom.cdx.json")).unwrap()).unwrap();
            let engine = &bom["components"][0];
            assert_eq!(engine["properties"][0], serde_json::json!({"name": "gay:target", "value": "x86_64-pc-windows-msvc"}));
            let names: Vec<&str> = engine["components"].as_array().unwrap().iter().filter_map(|c| c["name"].as_str()).collect();
            assert!(names.contains(&"windows-sys") && !names.contains(&"zbus"), "{names:?}");

            // A macOS engine: an app bundle named after the game, with the
            // game's app-id and title in its Info.plist and the game beside
            // the program inside it.
            let mac = dir.join("gay");
            fs::write(&mac, [0xcf, 0xfa, 0xed, 0xfe, 0, 0]).unwrap();
            let g = tmp("engine-mac-game");
            fs::create_dir_all(&g).unwrap();
            fs::write(g.join("main.ys"), "!ys-0\ndefn config():: {title: \"Farm & Co\", app-id: dev.example.farm}\n").unwrap();
            let out = tmp("engine-out-mac");
            run(args(&[g.to_str().unwrap(), "--out", out.to_str().unwrap(), "--engine", mac.to_str().unwrap()]), &TestNotices).unwrap();
            let app = out.join(format!("{}.app/Contents", g.file_name().unwrap().to_str().unwrap()));
            assert_eq!(fs::read(app.join("MacOS/gay")).unwrap(), fs::read(&mac).unwrap());
            assert_eq!(fs::read_dir(app.join("MacOS")).unwrap().count(), 1, "only code in Contents/MacOS");
            assert!(app.join("Resources/game/main.ys").is_file());
            assert_eq!(fs::read_to_string(app.join("Resources/name")).unwrap(), format!("{}\n", g.file_name().unwrap().to_str().unwrap()));
            let plist = fs::read_to_string(app.join("Info.plist")).unwrap();
            for want in ["<key>CFBundleIdentifier</key>\n\t<string>dev.example.farm</string>", "<string>Farm &amp; Co</string>", "<key>CFBundleExecutable</key>\n\t<string>gay</string>", "<true/>"] {
                assert!(plist.contains(want), "{want} in {plist}");
            }
            assert!(out.join("README.txt").is_file() && out.join("LICENSE.txt").is_file() && !out.join("gay").exists());
            assert_eq!(fs::read_to_string(out.join("THIRD_PARTY_NOTICES.txt")).unwrap(), TestNotices.desktop(Some("macos")).0);
            let bom: serde_json::Value = serde_json::from_str(&fs::read_to_string(out.join("sbom.cdx.json")).unwrap()).unwrap();
            assert_eq!(bom["components"][0]["properties"][0]["value"], "aarch64-apple-darwin");
            let names: Vec<&str> = bom["components"][0]["components"].as_array().unwrap().iter().filter_map(|c| c["name"].as_str()).collect();
            assert!(names.contains(&"objc2") && !names.contains(&"zbus"), "{names:?}");
            let readme = fs::read_to_string(out.join("README.txt")).unwrap();
            assert!(readme.contains(&format!("Open {}.app", g.file_name().unwrap().to_str().unwrap())) && readme.contains("Application Support"), "{readme}");
        }
    }

    #[test]
    fn desktop_bundle_to_zip() {
        let g = sample_game("zip");
        let out = tmp("bundle.zip.zip");
        run(args(&[g.to_str().unwrap(), "--out", out.to_str().unwrap()]), &TestNotices).unwrap();
        let mut z = zip::ZipArchive::new(fs::File::open(&out).unwrap()).unwrap();
        let top = out.file_stem().unwrap().to_str().unwrap();
        let names: Vec<String> = z.file_names().map(|n| n.unwrap().into_owned()).collect();
        let (d, c) = (data_dir(&g), code_dir(&g));
        for n in [&format!("{top}/{d}game/main.ys"), &format!("{top}/{d}game/assets/sub/a.png"),
                  &format!("{top}/{d}game/data/level.json"), &format!("{top}/{d}game/input.yaml"), &format!("{top}/README.txt")] {
            assert!(names.iter().any(|x| x == n), "missing {n} in {names:?}");
        }
        assert!(!names.iter().any(|n| n.contains("/lib/") || n.ends_with("/runtime")), "{names:?}");
        assert!(!names.iter().any(|n| n.contains("/saves/") || n.contains("/user/") || n.contains(".hidden")), "{names:?}");
        let exe = std::env::current_exe().unwrap();
        let exe_entry = format!("{top}/{c}{}", exe.file_name().unwrap().to_str().unwrap());
        assert_eq!(z.by_name(&exe_entry).unwrap().unix_mode().map(|m| m & 0o777), Some(0o755));
    }

    /// Every module a shipped file imports by a relative path ships too
    /// (frames.js was left out once, and every web export stopped at
    /// "loading…"). Not the wasm packages, nor remote.js (remote/web.rs adds it).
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
                        if dep.contains("/pkg/") || dep == "remote.js" { continue }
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
        let _guard = gay_core::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        if find_engine_pkg().is_none() {
            gay_test_skip::skip("web-pkg", &format!("web/engine/pkg not built (scripts/build-web.sh; looked in {:?})", search_dirs()));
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
        run(args(&[g.to_str().unwrap(), "--web", "--out", out.to_str().unwrap()]), &TestNotices).unwrap();
        let names = gay_formats::load::trusted_json(&fs::read_to_string(out.join("game/sources.json")).unwrap()).unwrap();
        assert!(names.as_array().unwrap().contains(&"src/util.ys".into()) && !names.to_string().contains("debug"), "{names}");
        assert!(!out.join("game/src/debug.ys").exists() && !out.join("game/assets/sub/big.psd").exists());
        assert!(out.join("game/assets/sub/a.png").is_file());
        let data = gay_formats::load::trusted_json(&fs::read_to_string(out.join("game/data.json")).unwrap()).unwrap();
        assert_eq!(data["level"]["n"], 1);
        assert!(data.get("secret").is_none(), "{data}");
        let files = fs::read_to_string(out.join("game/files.json")).unwrap();
        assert!(files.contains("src/util.ys") && !["debug", "secret", "psd", "tests/"].iter().any(|n| files.contains(n)), "{files}");
    }

    #[test]
    fn ignoring_main_ys_is_an_error() {
        let g = sample_game("ignore-main");
        fs::write(g.join(IGNORE_FILE), "*.ys\n").unwrap();
        let e = run(args(&[g.to_str().unwrap(), "--out", tmp("ignore-main-out").to_str().unwrap()]), &TestNotices).unwrap_err();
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
        run(args(&[g.to_str().unwrap(), "--out", out.to_str().unwrap()]), &TestNotices).unwrap();
        let d = out.join(data_dir(&g));
        assert!(d.join("game/main.ys").is_file() && !d.join("game/tests").exists());
    }
}
