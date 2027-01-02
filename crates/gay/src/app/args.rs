//! The command line: arguments, usage and runtime flags.

use super::*;
use gay_core::{game, platform, profiler, sandbox, ys};

pub(crate) struct Args {
    pub(crate) cmd: String,
    pub(crate) dir: PathBuf,
    pub(crate) seed: Option<u64>,
    pub(crate) record: Option<PathBuf>,
    pub(crate) input: Option<PathBuf>,
    pub(crate) out: Option<PathBuf>,
    pub(crate) ticks: Option<u64>,
    pub(crate) at: Vec<u64>,
    pub(crate) state: Option<PathBuf>,
    pub(crate) saves: Option<PathBuf>,
    /// `test`: only run test files whose name contains this.
    pub(crate) filter: Option<String>,
    pub(crate) mute: bool,
    /// `test --web`: the game's browser build in a real browser against the
    /// desktop's run (src/tools/webtest.rs); `--renderer` picks what draws it.
    pub(crate) web: bool,
    /// `test --coverage`, `--jobs` and `--limit`.
    pub(crate) test: testrun::Options,
    pub(crate) renderer: Option<String>,
    /// `test --web --settle SECONDS`: the page plays this long first, for what it loads.
    pub(crate) settle: Option<f64>,
    /// `run --net URL`: play online through the relay at URL.
    pub(crate) net: Option<String>,
    /// `run --net URL --watch`: watch the room's game instead of playing.
    pub(crate) watch: bool,
    pub(crate) players: usize,
    /// `--delay`: None takes the default for the game's netcode.
    pub(crate) delay: Option<u64>,
    /// `--netcode rollback|lockstep`, over the game's `netcode` config (to
    /// try a game both ways).
    pub(crate) netcode: Option<bool>,
    /// `run --relay URL`: start in that relay's lobby.
    pub(crate) relay: Option<String>,
    /// `run --name N` and `--meta JSON`: what this player tells the others
    /// in their hello (env.net.meta; `--name` is its "name").
    pub(crate) meta: serde_json::Map<String, Value>,
    /// `edit --editor DIR`: run the editor game from DIR instead of the
    /// one built into the binary.
    pub(crate) editor: Option<PathBuf>,
    /// `edit --cmd CMDS`: run editor commands without a window
    /// (src/tools/editcmd.rs); "-" reads them from stdin.
    pub(crate) cmds: Option<String>,
    /// `run --profile` / `shot --profile`: count calls and time per YS
    /// function (ysc) and print the table at the end (crates/gay-core/src/profiler.rs).
    pub(crate) profile: bool,
    /// `--profile-out`, `--flame`, `--trace`: profile files written at the
    /// end (each turns `profile` on).
    pub(crate) prof: profiler::Opts,
    /// `run --history N`: states kept for time travel (0: none), over the game's `history` config.
    pub(crate) history: Option<usize>,
    /// `movie --from/--to/--fps/--scale` (src/tools/movie.rs).
    pub(crate) movie: movie::Opts,
    /// `--locale CODE[,CODE..]`: the player's languages for `tr`, in place
    /// of the system's (docs/prelude/lang.md).
    pub(crate) locale: Option<Vec<String>>,
    /// `--server NAME=URL` (repeatable): config servers pointed elsewhere.
    pub(crate) servers: Vec<(String, String)>,
    /// `--param NAME=VALUE` (repeatable): `env.params`.
    pub(crate) params: Vec<(String, String)>,
    /// `--vfx-quality Q`: the share of cosmetic particles drawn, 0..1. `run`
    /// takes the game's `vfx-quality` config without it; `shot`, `movie`
    /// and the editor's `--cmd` shots draw them all (1) unless it is given.
    pub(crate) vfx_quality: Option<f64>,
    /// `vfx-strip --times/--cell/--cols/--origin/--with/--burst` (crates/gay-devtools/src/vfxstrip.rs).
    pub(crate) strip: vfxstrip::Opts,
    /// `run --secrets auto|keychain|file`: where the secret effect keeps
    /// secrets (crates/gay-desktop/src/secrets.rs); `GAY_SECRETS` without it.
    pub(crate) secrets: Option<String>,
    /// `run --sandboxed`: a game someone else made, given only `allow`
    /// (`--allow`, crates/gay-core/src/sandbox.rs).
    pub(crate) sandboxed: bool,
    pub(crate) allow: sandbox::Allow,
    /// `run --remote URL`: link to an editor on another machine for
    /// debugging (src/remote/).
    pub(crate) remote: Option<String>,
    pub(crate) wallpaper: Wallpaper,
}

/// `run --wallpaper` and the options that go with it (docs/wallpaper.md).
#[derive(Default)]
pub(crate) struct Wallpaper {
    pub(crate) on: bool,
    /// `--screen NAME`: the screen it is on.
    pub(crate) screen: Option<String>,
    /// `--fps N`: the most frames a second.
    pub(crate) fps: Option<f64>,
    /// `--scale N`: the picture's size over the screen's.
    pub(crate) scale: Option<f64>,
    /// `--mouse`: the mouse over the desktop goes to the game.
    pub(crate) mouse: bool,
    /// `--always`: play on below windows and on battery.
    pub(crate) always: bool,
    /// `--sound`: with its sound, which is off without it.
    pub(crate) sound: bool,
}

impl Wallpaper {
    /// Check the command line `a` as a whole, and start the game as one that is a wallpaper.
    fn settle(a: &mut Args) -> Result<()> {
        let w = &a.wallpaper;
        if !w.on {
            let given = [("--screen", w.screen.is_some()), ("--fps", w.fps.is_some()), ("--scale", w.scale.is_some()), ("--mouse", w.mouse), ("--always", w.always), ("--sound", w.sound)];
            if let Some((flag, _)) = given.iter().find(|(_, given)| *given) {
                bail!("{flag} is for gay run --wallpaper");
            }
            return Ok(());
        }
        let other = [("--net", a.net.is_some()), ("--relay", a.relay.is_some()), ("--remote", a.remote.is_some()), ("--replay", a.input.is_some())];
        if let Some((flag, _)) = other.iter().find(|(_, given)| *given) {
            bail!("--wallpaper cannot be used with {flag}");
        }
        a.mute |= !w.sound;
        if !a.params.iter().any(|(name, _)| name == "wallpaper") {
            a.params.push(("wallpaper".into(), "1".into()));
        }
        Ok(())
    }
}

/// `gay --help` prints it; a command line that does not parse fails with it.
pub(crate) const USAGE: &str = "usage:\n  gay --help | --version\n  gay run <game-dir> [--profile] [--profile-out F.json] [--flame F.svg|F.folded] [--trace F.json] [--seed N] [--record FILE] [--replay FILE] [--history N] [--mute] [--net ws://HOST:PORT/ROOM [--players N] [--delay N] [--netcode rollback] [--watch]] [--relay ws://HOST:PORT] [--remote ws://PC:PORT/?token=T] [--locale CODE] [--vfx-quality Q] [--secrets auto|keychain|file] [--server NAME=URL] [--param NAME=VALUE] [--wallpaper [--screen NAME] [--fps N] [--scale N] [--mouse] [--sound] [--always]] [--sandboxed [--allow all|capture|net|notify|open|secrets|http-local|http=HOST,..]]\n  gay edit <dir> [--editor DIR] [--seed N] [--record FILE] [--mute] [--cmd CMDS|-] [--profile] [--profile-out F.json] [--flame F.svg|F.folded] [--trace F.json]\n  gay token keygen|new|check ...\n  gay replay <game-dir> <FILE>\n  gay shot <game-dir> --out FILE.png [--scale N] [--profile] [--profile-out F.json] [--flame F.svg|F.folded] [--trace F.json] [--input FILE] [--ticks N] [--at T1,T2] [--seed N] [--state FILE.json] [--saves DIR] [--locale CODE] [--vfx-quality Q]\n  gay movie <game-dir> --input FILE --out DIR|FILE.gif|FILE.mp4 [--from SECS] [--to SECS] [--fps N] [--scale N] [--mute] [--seed N] [--saves DIR] [--locale CODE] [--vfx-quality Q]\n  gay vfx-strip <game-dir> <particles> --out FILE.png [--times T1,T2,..] [--seed N] [--cell WxH] [--cols N] [--origin X,Y] [--with JSON] [--burst N] [--vfx-quality Q]\n  gay test <game-dir> [NAME] [--coverage] [--jobs N] [--limit SECONDS] [--locale CODE] | --web [--input FILE] [--ticks N] [--seed N] [--renderer webgl|webgpu] [--settle SECONDS] [--out DIR]\n  gay doc [<dir>|<plugin>...] [--out DIR] [--private] [--no-prelude] [--no-builtin] [--missing] [--json]\n  gay bench [--rollback [--input FILE]] [--games DIR] [--only NAME,..] [--update] [--tolerance PCT] [--gpu]\n  gay fuzz <game-dir> [--time SECONDS] [--depth TICKS] [--input FILE] [--seed N] [--fuzz-seed N] [--keys NAME,..] [--saves DIR] [--out DIR] [--step-limit MS] [--memory MB] [--shrink SECONDS] [--json]\n  gay mutate <game-dir> [--only FILE] [--input FILE]... [--time SECONDS] [--jobs N] [--json]\n  gay mcp [<game-dir>] [--seed N] [--read-only] [--live] [--window | --listen [PORT] [--address HOST]] | --edit [<game-dir>] [--live] [--window | --editor DIR]\n  gay bundle <game-dir> --out DIR|FILE.zip [--web]\n  gay send <game-dir> NAME=VALUE...\n  gay secrets [list] | forget <game-dir|id>\n  gay pkg add|update|install|verify|list|remove <game-dir>|--editor ...\n  gay fmt <game-dir|file.ys>... [--check]\n  gay yarn tag <game-dir> [--check] | strings <game-dir>\n  gay lint <game-dir|script.ys>... [-D|-W|-A RULE]... [--max-line N] [--no-layout] [--strict] [--json] | --rules | --explain RULE\n  gay lsp [--stdio]\n  gay server <args..>  run, test or build a server app (docs/server.md)\n  gay licenses [--self | --web] [--yaml]\n  gay sbom <game-dir>|--engine [--web] [--out FILE]\n  gay script FILE.ys [ARGS..]\n  gay dump <game-dir> [--seed N]";

pub(crate) fn parse_args() -> Result<Args> {
    parse_args_from(cli_args().skip(1))
}

pub(crate) fn parse_args_from(mut it: impl Iterator<Item = String>) -> Result<Args> {
    let usage = USAGE;
    let cmd = it.next().context(usage)?;
    let dir = PathBuf::from(it.next().context(usage)?);
    let mut a = Args { cmd, dir, test: Default::default(), seed: None, record: None, input: None, out: None, ticks: None, at: vec![], state: None, saves: None, filter: None, mute: false, web: false, renderer: None, settle: None, net: None, watch: false, players: 0, delay: None, netcode: None, relay: None, meta: Default::default(), editor: None, cmds: None, profile: false, history: None, locale: None, movie: Default::default(), vfx_quality: None, strip: Default::default(), prof: Default::default(), secrets: None, servers: vec![], params: vec![], sandboxed: false, allow: Default::default(), remote: None, wallpaper: Default::default() };
    let mut replay_flag = false;
    while let Some(flag) = it.next() {
        if flag == "--mute" {
            a.mute = true;
            continue;
        }
        if flag == "--coverage" && a.cmd == "test" {
            a.test.coverage = true;
            continue;
        }
        if flag == "--web" && a.cmd == "test" {
            a.web = true;
            continue;
        }
        if flag == "--sandboxed" && a.cmd == "run" {
            a.sandboxed = true;
            continue;
        }
        if a.cmd == "run" {
            let on = match flag.as_str() {
                "--wallpaper" => Some(&mut a.wallpaper.on),
                "--mouse" => Some(&mut a.wallpaper.mouse),
                "--always" => Some(&mut a.wallpaper.always),
                "--sound" => Some(&mut a.wallpaper.sound),
                _ => None,
            };
            if let Some(on) = on {
                *on = true;
                continue;
            }
        }
        if flag == "--profile" && matches!(a.cmd.as_str(), "run" | "shot" | "edit") {
            a.profile = true;
            continue;
        }
        let mut val = || it.next().with_context(|| format!("{flag} needs a value"));
        match flag.as_str() {
            "--jobs" if a.cmd == "test" => {
                a.test.jobs = val()?.parse().ok().filter(|n| *n > 0).context("--jobs wants a number above 0")?;
            }
            "--limit" if a.cmd == "test" => {
                let secs: f64 = val()?.parse().ok().filter(|s: &f64| *s > 0.0 && s.is_finite()).context("--limit wants seconds, more than 0")?;
                a.test.limit = secs * 1000.0;
            }
            "--profile-out" if matches!(a.cmd.as_str(), "run" | "shot" | "edit") => {
                a.prof.out = Some(val()?.into());
                a.profile = true;
            }
            "--flame" if matches!(a.cmd.as_str(), "run" | "shot" | "edit") => {
                a.prof.flame = Some(val()?.into());
                a.profile = true;
            }
            "--trace" if matches!(a.cmd.as_str(), "run" | "shot" | "edit") => {
                a.prof.trace = Some(val()?.into());
                a.profile = true;
            }
            "--seed" => a.seed = Some(val()?.parse()?),
            "--secrets" if a.cmd == "run" => a.secrets = Some(val()?),
            "--allow" if a.cmd == "run" => a.allow.add(&val()?)?,
            "--server" => {
                let v = val()?;
                let (name, url) = v.split_once('=').filter(|(n, u)| !n.is_empty() && !u.is_empty()).with_context(|| format!("--server wants NAME=URL, not {v:?}"))?;
                a.servers.push((name.to_string(), url.to_string()));
            }
            "--param" => {
                let v = val()?;
                let (name, value) = v.split_once('=').with_context(|| format!("--param wants NAME=VALUE, not {v:?}"))?;
                a.params.push((name.to_string(), value.to_string()));
            }
            "--locale" => a.locale = Some(val()?.split(',').map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect()),
            "--record" => a.record = Some(val()?.into()),
            "--replay" if a.cmd == "run" => {
                anyhow::ensure!(!replay_flag, "--replay given more than once");
                anyhow::ensure!(a.input.is_none(), "--replay cannot be used with --input");
                a.input = Some(val()?.into());
                replay_flag = true;
            }
            "--input" => {
                anyhow::ensure!(!replay_flag, "--replay cannot be used with --input");
                a.input = Some(val()?.into());
            }
            "--out" => a.out = Some(val()?.into()),
            "--ticks" => a.ticks = Some(val()?.parse()?),
            "--state" => a.state = Some(val()?.into()),
            "--renderer" if a.cmd == "test" => a.renderer = Some(val()?),
            "--settle" if a.cmd == "test" => {
                let s: f64 = val()?.parse()?;
                anyhow::ensure!(s.is_finite() && (0.0..=600.0).contains(&s), "--settle wants seconds, 0 to 600");
                a.settle = Some(s);
            }
            "--saves" => a.saves = Some(val()?.into()),
            "--net" => a.net = Some(val()?),
            "--relay" => a.relay = Some(val()?),
            "--remote" => a.remote = Some(val()?),
            "--name" => {
                a.meta.insert("name".into(), json!(val()?));
                gay_formats::wire::check_meta(Some(&Value::Object(a.meta.clone()))).map_err(|e| anyhow::anyhow!("--name: {e}"))?;
            }
            "--meta" => {
                let m = gay_formats::load::load::<gay_formats::load::Json>(val()?.as_bytes()).map_err(|e| anyhow::anyhow!("--meta wants a JSON map: {e}"))?.0;
                a.meta.extend(gay_formats::wire::check_meta(Some(&m)).map_err(|e| anyhow::anyhow!("--meta: {e}"))?);
                gay_formats::wire::check_meta(Some(&Value::Object(a.meta.clone()))).map_err(|e| anyhow::anyhow!("--meta: {e}"))?;
            }
            "--editor" => a.editor = Some(val()?.into()),
            "--cmd" if a.cmd == "edit" => a.cmds = Some(val()?),
            "--players" => a.players = val()?.parse()?,
            "--watch" if a.cmd == "run" => a.watch = true,
            "--delay" => a.delay = Some(val()?.parse()?),
            "--netcode" => a.netcode = Some(match val()?.as_str() {
                "rollback" => true,
                "lockstep" => false,
                n => bail!("--netcode {n}: use lockstep or rollback"),
            }),
            "--from" if a.cmd == "movie" => a.movie.from = Some(val()?.parse()?),
            "--to" if a.cmd == "movie" => a.movie.to = Some(val()?.parse()?),
            "--fps" if a.cmd == "movie" => a.movie.fps = Some(val()?.parse()?),
            "--scale" if a.cmd == "movie" || a.cmd == "shot" => a.movie.scale = Some(val()?.parse()?),
            "--screen" if a.cmd == "run" => a.wallpaper.screen = Some(val()?),
            "--fps" if a.cmd == "run" => {
                a.wallpaper.fps = Some(val()?.parse().ok().filter(|f| (1.0..=1000.0).contains(f)).context("--fps wants frames a second, 1 to 1000")?);
            }
            "--scale" if a.cmd == "run" => {
                a.wallpaper.scale = Some(val()?.parse().ok().filter(|s| (0.1..=2.0).contains(s)).context("--scale wants a number from 0.1 to 2")?);
            }
            "--history" if a.cmd == "run" => a.history = Some(val()?.parse().context("--history needs a whole number of states (0 for none)")?),
            "--vfx-quality" => {
                let q: f64 = val()?.parse().context("--vfx-quality needs a number from 0 to 1")?;
                anyhow::ensure!((0.0..=1.0).contains(&q), "--vfx-quality needs a number from 0 to 1, got {q}");
                a.vfx_quality = Some(q);
            }
            "--at" => a.at = val()?.split(',').map(|s| s.trim().parse()).collect::<Result<_, _>>()?,
            "--times" if a.cmd == "vfx-strip" => {
                a.strip.times = Some(val()?.split(',').map(|s| s.trim().parse::<f64>()).collect::<Result<_, _>>().context("--times needs seconds, such as 0,0.5,1")?)
            }
            "--cell" if a.cmd == "vfx-strip" => a.strip.cell = Some(vfxstrip::parse_cell(&val()?)?),
            "--cols" if a.cmd == "vfx-strip" => a.strip.cols = Some(val()?.parse()?),
            "--burst" if a.cmd == "vfx-strip" => a.strip.burst = Some(val()?.parse()?),
            "--origin" if a.cmd == "vfx-strip" => {
                let v = val()?;
                let (x, y) = v.split_once(',').context("--origin needs X,Y")?;
                a.strip.origin = Some((x.trim().parse()?, y.trim().parse()?));
            }
            "--with" if a.cmd == "vfx-strip" => {
                let v = gay_formats::load::load::<gay_formats::load::Json>(val()?.as_bytes()).context("--with needs a JSON map of params")?.0;
                a.strip.with = Some(v.as_object().cloned().context("--with needs a JSON map of params")?);
            }
            other if a.cmd == "vfx-strip" && a.filter.is_none() => a.filter = Some(other.into()),
            other if a.cmd == "replay" && a.input.is_none() => a.input = Some(other.into()),
            other if a.cmd == "test" && a.filter.is_none() => a.filter = Some(other.into()),
            other => bail!("unknown argument {other}\n{usage}"),
        }
    }
    anyhow::ensure!(!a.watch || a.net.is_some(), "--watch needs --net URL (the room to watch)");
    anyhow::ensure!(a.sandboxed || a.allow == sandbox::Allow::default(), "--allow is for --sandboxed runs");
    Wallpaper::settle(&mut a)?;
    if replay_flag {
        anyhow::ensure!(a.net.is_none(), "--replay cannot be used with --net");
        a.cmd = "replay".into();
    }
    Ok(a)
}

/// `gay dump <game-dir>`: print, as one JSON object, what the engine
/// loads and passes for this game: the YS programs (`prelude`; `source`, the
/// game's files with the plugins line and the driver; `test_assert` and
/// `test_game` for test files), init's `env`, the `fonts` metrics handed to
/// the prelude and the `tick_rate`, for running a game outside the engine
/// (such as on the `ysc` binary). `shaders` holds the WGSL modules made from the game's
/// `defshader`s ({name: {"2d", "3d"}}, null where a shader can't draw that) and
/// `shader_problems` the ones that failed; web/shaders.e2e.mjs gives them to a browser. `test_game`'s helpers call natives only
/// `gay test` defines (`engine-test-picks`, the `engine-test-physics-*` ones
/// in crates/gay-devtools/src/testphys.rs), so outside it they need stand-ins. The prelude's
/// shaping natives (`text-impl-advs` and friends, crates/gay-core/src/text_fns.rs)
/// are defined by the dump itself: `prelude` starts with stand-ins answering
/// nil, so text-width adds up the per-character `fonts` table, without kerning.
pub(crate) fn dump(args: Args) -> Result<()> {
    let game = Game::open(&args.dir, args.seed.unwrap_or(1), Saves::default())?;
    if let Some(e) = &game.error {
        bail!("{e}");
    }
    let (texts, packages) = game::game_texts(&platform::Native, &args.dir)?;
    let pre = game::plugin_setup(&platform::Native, &args.dir, texts.iter().map(|(n, _)| n.as_str()), &packages).map_err(anyhow::Error::msg)?.line;
    let (body, _) = game::join_sources(1 + pre.lines().count() as i64, &texts);
    let (mut fonts, _) = gay_render::fonts::metrics_of(game::game_fonts(&platform::Native, &args.dir), |p| std::fs::read(p));
    gay_render::fonts::add_fallbacks(&mut fonts, &game.config.font_fallbacks);
    let (shaders, shader_problems) = gay_render::gpu::compile_shaders(&game.shaders);
    let shaders: serde_json::Map<_, _> = shaders.into_iter().map(|s| (s.name, json!({"2d": s.wgsl.ok(), "3d": s.wgsl3d.ok()}))).collect();
    println!(
        "{}",
        json!({
            "prelude": format!("!ys-0\n{}{}=>: nil\n", gay_core::text_fns::STAND_INS, game::PRELUDE),
            "source": format!("!ys-0\n{pre}{body}{}\n=>: nil\n", game::DRIVER),
            "test_assert": game::TEST_ASSERT,
            "test_game": testrun::TEST_GAME,
            "env": game.env(),
            "fonts": fonts,
            "lang": game.lang_arg(),
            "tick_rate": game.config.tick_rate,
            "shaders": shaders,
            "shader_problems": shader_problems,
        })
    );
    Ok(())
}

pub(crate) fn time_seed() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1)
        % 2147483648
}

/// `--runtime ysc` anywhere on the command line, or `GAY_ENGINE_RUNTIME=ysc`,
/// is accepted and changes nothing: ysc is the only YS runtime (crates/gay-core/src/ys.rs).
/// `libys`, removed in 0.3.0, is an error that says so. The flag is taken
/// out of the arguments the commands see, so every command takes it.
pub(crate) fn take_runtime_flag() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let value = match args.iter().position(|a| a == "--runtime" || a.starts_with("--runtime=")) {
        Some(i) => match args[i].strip_prefix("--runtime=") {
            Some(v) => v.to_string(),
            None => args.get(i + 1).cloned().context("--runtime needs a value: ysc")?,
        },
        None => match std::env::var("GAY_ENGINE_RUNTIME") {
            Ok(v) if !v.is_empty() => v,
            _ => return Ok(()),
        },
    };
    check_runtime_name(&value)
}

pub(crate) fn check_runtime_name(value: &str) -> Result<()> {
    match value {
        "ysc" => Ok(()),
        "libys" => bail!("--runtime libys: {}", ys::LIBYS_REMOVED),
        _ => bail!("--runtime: unknown runtime {value:?} (the only one is ysc)"),
    }
}

/// Whether `a` is Finder's `-psn_0_12345` argument.
pub(crate) fn is_psn(a: &str) -> bool {
    a.strip_prefix("-psn_").is_some_and(|r| !r.is_empty() && r.chars().all(|c| c.is_ascii_digit() || c == '_'))
}

/// The command line without `--runtime X` (see `take_runtime_flag`).
pub(crate) fn cli_args() -> std::vec::IntoIter<String> {
    let mut out = Vec::new();
    let mut it = std::env::args().enumerate();
    while let Some((i, a)) = it.next() {
        if a == "--runtime" {
            it.next();
        } else if cfg!(target_os = "macos") && i == 1 && is_psn(&a) {
            // Finder may still pass a process serial number to an app it
            // opens (the first time, after Gatekeeper asked): not ours.
        } else if !a.starts_with("--runtime=") {
            out.push(a);
        }
    }
    out.into_iter()
}

#[cfg(test)]
mod tests {
    /// docs/commands.md's table has a row for every command `gay --help` lists.
    #[test]
    fn commands_doc_lists_every_command() {
        let doc = include_str!("../../../../docs/commands.md");
        let mut missing = Vec::new();
        for line in super::USAGE.lines() {
            let Some(name) = line.trim_start().strip_prefix("gay ").and_then(|r| r.split_whitespace().next()) else { continue };
            if name.starts_with('-') {
                continue;
            }
            if !doc.contains(&format!("| `gay {name}")) {
                missing.push(name);
            }
        }
        assert!(missing.is_empty(), "docs/commands.md has no row for gay {missing:?}: add one to its Commands table");
    }
}
