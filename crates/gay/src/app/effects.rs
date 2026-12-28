//! Effects a tick returns that the desktop app carries out (images, fs answers, picks, hosted games, fullscreen).

use super::*;
use gay_core::files::Picture;
use gay_core::sandbox;

/// The logical size an input was made for: its `screen`, when it has one.
pub(crate) fn input_screen(input: &Value) -> Option<(u32, u32)> {
    let s = input.get("screen")?;
    let dim = |k: &str| s.get(k).and_then(Value::as_u64).filter(|&n| n > 0).map(|n| n as u32);
    Some((dim("width")?, dim("height")?))
}

//----------------------------------------------------------------- effects

/// The `content-scale` effect's zoom: a number from 0.5 to 4 (1 is the
/// display's own size).
pub fn content_scale(v: &Value) -> Result<f64, String> {
    match v.as_f64() {
        Some(k) if (0.5..=4.0).contains(&k) => Ok(k),
        _ => Err(format!("content-scale wants a number from 0.5 to 4, not {v}")),
    }
}

/// The pictures that came back for `"as" "image"` http requests go to the
/// renderer as the input that answers them is handed to the game, and an
/// answer naming one the renderer lacks (a replay, `shot`, `movie`: nothing
/// is fetched) gets a stand-in of its size.
///
/// Asset packs (`"as" "pack"`) are mounted the same way: the ones that came
/// back, and for a replay the kept copy each answer names
/// (crates/gay-packages/src/runtime_packs.rs).
pub(crate) fn answer_images(game: &mut Game, gpu: Option<&mut gay_render::gpu::Gpu>, input: &Value) {
    let packs = std::mem::take(&mut game.http.packs);
    if !packs.is_empty() || input.get("http").is_some() {
        runtime_packs::answer_packs(&game.dir, packs, input);
    }
    let images = std::mem::take(&mut game.http.images);
    if let Some(g) = gpu {
        for (name, img) in images {
            g.add_image(&name, img.0);
        }
        g.image_placeholders(input.get("http"));
    }
}

/// The playing videos' new frames (#908) go to the renderer, each as an
/// image named by its video's id. `exact`: wait for each frame (`shot`,
/// `movie`); a window draws the newest one ready, dropping frames on a slow
/// machine rather than holding the game back.
pub(crate) fn video_pictures(game: &mut Game, gpu: Option<&mut gay_render::gpu::Gpu>, exact: bool) {
    let Some(g) = gpu else { return };
    for id in game.video_drops() {
        g.drop_image(&id);
    }
    for (id, p) in game.video_pictures(exact) {
        let (w, h) = (p.width, p.height);
        if !g.write_live(&id, w, h, p.rgba) {
            gay_formats::note!("[video] {id}: a {w}x{h} picture this GPU can't hold, or the wrong number of bytes for it");
        }
    }
}

/// Perform effects returned by update. Returns false if the game asked to
/// quit. Only a `live` window (not a replay) opens an `open` effect's
/// address; without a clipboard (shot, replays) `copy` does nothing; without a
/// window the cursor stays as it is; without gamepads (shot, a hosted game,
/// no gamepad support) a rumble is printed. `mesh-make`, `mesh-free` and
/// `image-drop` go to the renderer, when there is one.
pub(crate) fn apply_effects(
    gpu: Option<&mut gay_render::gpu::Gpu>,
    fx: &[Value],
    window: Option<&dyn Window>,
    audio: &mut Audio,
    clip: Option<&mut gay_desktop::clipboard::Clipboard>,
    pads: Option<&mut gay_desktop::gamepad::Gamepads>,
    cursors: Option<&mut gay_desktop::windowfx::Cursors>,
    live: bool,
) -> bool {
    let (mut clip, mut pads, mut cursors, mut gpu) = (clip, pads, cursors, gpu);
    let mut keep = true;
    for e in fx {
        if e.get("sound").is_some_and(Value::is_string) {
            audio.sound(e);
        } else if e.get("sound-make").is_some() {
            audio.make(e);
        } else if e.get("sound-stop").is_some() {
            audio.stop(e);
        } else if e.get("music").is_some() {
            audio.music(e);
        } else if gay_desktop::audio::is_bus_effect(e) {
            audio.bus(e);
        } else if gay_desktop::audio::is_volume_effect(e) {
            audio.volume(e);
        } else if gay_desktop::audio::is_listener_effect(e) {
            audio.listener(e);
        } else if e.get("log").is_some() && gay_core::notes::hushed() {
            // Said when the run was played (a take's movie plays it again).
        } else if let Some(m) = e.get("log") {
            let line = format!("[log] {}", m.as_str().map(str::to_string).unwrap_or_else(|| m.to_string()));
            gay_core::notes::record(&line);
            println!("{line}");
        } else if e.get("mesh-make").is_some() || e.get("mesh-free").is_some() {
            if let Some(g) = gpu.as_deref_mut() {
                g.mesh_effect(e);
            }
        } else if let Some(n) = e.get("image-drop") {
            match (n.as_str(), gpu.as_deref_mut()) {
                (Some(name), Some(g)) => g.drop_image(name),
                (None, _) => gay_formats::note!("image-drop wants a name, not {n}"),
                _ => {}
            }
        } else if let Some(v) = e.get("font-fallback") {
            if let Some(g) = gpu.as_deref_mut() {
                gay_desktop::sysfont::apply(g, v);
            }
        } else if let Some(t) = e.get("title").and_then(Value::as_str) {
            if let Some(w) = window {
                w.set_title(t);
            }
        } else if e.get("window-drag").is_some() {
            // Only while a mouse button is held: the window then follows
            // the mouse until it is let go (a window with no title bar).
            if let (Some(w), true) = (window, live)
                && let Err(err) = w.drag_window()
            {
                gay_formats::note!("window-drag: {err}");
            }
        } else if let Some(f) = e.get("fullscreen") {
            if let Some(w) = window {
                let on = match f {
                    Value::Bool(b) => *b,
                    _ => w.fullscreen().is_none(), // "toggle" (or anything else)
                };
                set_fullscreen(w, on);
            }
        } else if let Some(t) = e.get("copy") {
            if let Some(c) = clip.as_deref_mut() {
                c.copy(t.as_str().map(str::to_string).unwrap_or_else(|| t.to_string()).as_str());
            }
        } else if let Some(u) = e.get("open") {
            match gay_desktop::opener::url(u) {
                Ok(u) if sandbox::denies("open") => println!("[open] {u} (not opened: a sandboxed game, without --allow open)"),
                Ok(u) if live => gay_desktop::opener::open(u),
                Ok(u) => println!("[open] {u} (not opened: not a live window)"),
                Err(m) => {
                    // The refused address is for the terminal only.
                    gay_core::notes::record("[open] refused an address: open takes http, https and mailto only");
                    eprintln!("{m}");
                }
            }
        } else if let Some(v) = e.get("screen-keyboard") {
            if live {
                gay_desktop::screen_keyboard::apply(v);
            }
        } else if let Some(c) = e.get("cursor") {
            match gay_desktop::windowfx::parse_cursor(c) {
                Ok(c) => {
                    if let (Some(w), Some(cur)) = (window, cursors.as_deref_mut()) {
                        cur.set(w, c);
                    }
                }
                Err(m) => gay_formats::note!("{m}"),
            }
        } else if let Some(r) = gay_desktop::gamepad::Rumble::parse(e) {
            match r {
                Ok(r) => {
                    if !pads.as_deref_mut().is_some_and(|p| p.rumble(&r)) {
                        println!("{}", r.log_line());
                    }
                }
                Err(m) => gay_formats::note!("{m}"),
            }
        } else if e.get("save").is_some()
            || e.get("_save").is_some()
            || e.get("lobby").is_some()
            || e.get("pack-forget").is_some()
            || e.get("ask-close").is_some()
            || e.get("ime").is_some()
            || e.get("content-scale").is_some()
            || e.get("take").is_some()
            || e.get("update-again").is_some()
            || e.get("wake-in").is_some()
            || e.get("window").is_some()
            || e.get("window-close").is_some()
            || e.get("to-host").is_some()
            || host::Hosts::is_effect(e)
        {
            // Game::update handles saves, App::finish_tick the lobby, takes (a live run's),
            // pack-forget, ask-close, content-scale, update-again and wake-in (schedule)
            // and windows (crates/gay-desktop/src/desk.rs), and host_after the hosted games.
            // to-host goes to the hosting game (src/host.rs); a game that
            // runs on its own has none, and its messages go nowhere.
        } else if e.get("quit").is_some() {
            keep = false;
        } else {
            // Its values may be the player's: the log has its keys only.
            let keys = e.as_object().map(|m| m.keys().map(String::as_str).collect::<Vec<_>>().join(" "));
            gay_core::notes::record(&format!("unknown effect: {}", keys.unwrap_or_default()));
            eprintln!("unknown effect: {e}");
        }
    }
    keep
}

/// Answer the game's fs requests as input.fs, reading canvases back from
/// the renderer for a `write` or `save-as` of one (#688), and drawing the
/// view at `logical` size for a `write` of the screen.
pub(crate) fn answer_fs(game: &mut Game, gpu: Option<&mut gay_render::gpu::Gpu>, logical: (u32, u32), input: &mut Value) {
    let Some(g) = gpu else { return game.answer_fs(input) };
    // Drawn before the requests run, which borrow the game.
    let screen = if game.saves_screen(input) { screen_png(game, g, logical) } else { Err("not asked for".into()) };
    if game.saves_canvas(input) {
        (g.tick, g.time) = (game.tick, game.time());
        g.finish_canvases(logical, game.view.nodes());
    }
    game.answer_fs_with(input, &mut |p| match p {
        Picture::Canvas(name) => g.canvas_png(name),
        Picture::Screen => screen.clone(),
    });
}

/// The game's picture now, as a PNG of its own size: what `shot` saves,
/// without the F1 overlay.
fn screen_png(game: &Game, gpu: &mut gay_render::gpu::Gpu, logical: (u32, u32)) -> Result<Vec<u8>, String> {
    (gpu.tick, gpu.time) = (game.tick, game.time());
    let hud = std::mem::take(&mut gpu.hud);
    let made = gpu.render_to_image(logical, game.config.background, game.view.nodes(), None);
    gpu.hud = hud;
    let mut png = std::io::Cursor::new(Vec::new());
    made.and_then(|img| Ok(img.write_to(&mut png, image::ImageFormat::Png)?)).map_err(|e| format!("the screen: {e:#}"))?;
    Ok(png.into_inner())
}

/// Put the answers to everything the last update asked for into `input`, before the next update:
/// picks, files, save slots, http, sources and notifications. A step with no window does this
/// (`edit --cmd`, `gay fuzz`); an input that already has an answer (a replay) keeps it.
pub(crate) fn answer_all(game: &mut Game, mut gpu: Option<&mut gay_render::gpu::Gpu>, logical: (u32, u32), input: &mut Value, hosts: &mut host::Hosts) {
    answer_picks(game, gpu.as_deref_mut(), logical, input, hosts);
    answer_fs(game, gpu, logical, input);
    game.answer_load(input);
    game.answer_http(input);
    game.answer_sources(input);
    game.answer_notify(input);
}

/// Answer the last update's `pick` effects (see draw::pick_view) as
/// input.picks, against the view as drawn at `logical` size. An input that
/// already has picks (a replay) keeps them. Online games (and their
/// replays) get no picks: each machine's view and mouse differ, so an answer
/// in the shared input would desync the players.
pub(crate) fn answer_picks(game: &Game, gpu: Option<&mut gay_render::gpu::Gpu>, logical: (u32, u32), input: &mut Value, hosts: &mut host::Hosts) {
    if game.picks.is_empty() || !game.net.is_null() || input.get("picks").is_some() || !input.is_object() {
        return;
    }
    input["picks"] = match gpu {
        Some(g) => {
            // A question about a particle system (host-particles) needs the
            // systems as they are now, hosted games' too, even before the
            // first frame drew them.
            if game.picks.iter().any(gay_render::draw::is_particle_ask) {
                g.set_particles(&hosts.particles(&game.particles));
            }
            g.pick(game.view.nodes(), logical, &game.picks)
        }
        None if game.picks.iter().any(gay_render::draw::is_particle_ask) => {
            let mut lib = gay_particles::Library::new();
            lib.set(&hosts.particles(&game.particles));
            gay_render::draw::pick_view_with(&mut gay_render::draw::ParticlesOnly(lib), game.view.nodes(), 1.0, logical, &game.picks, hosts.views())
        }
        None if game.picks.iter().any(|e| gay_render::draw::is_mesh_ask(e) || gay_render::draw::is_preload_ask(e)) => {
            gay_render::draw::pick_view_with(&mut gay_render::draw::MeshFiles::of_dir_with_mounts(&game.dir, hosts.mesh_mounts()), game.view.nodes(), 1.0, logical, &game.picks, hosts.views())
        }
        None => gay_render::draw::pick_view_with(&mut gay_render::draw::NoTextures, game.view.nodes(), 1.0, logical, &game.picks, hosts.views()),
    };
}

/// The files a game wrote (paths in its folder, `root`) that the renderer may
/// have loaded: its own `assets/...`, and those in a hosted game's
/// `assets/` as that game's scoped names, so a picture written for a game
/// in a viewport (the sketch's Draw, the editor's Pixel tool) shows instead
/// of the old one, or of none.
pub(crate) fn written_assets(hosts: &host::Hosts, root: &std::path::Path, written: &[String]) -> Vec<String> {
    let dirs: Vec<(String, std::path::PathBuf)> = hosts.dirs().map(|(id, d)| (id.clone(), d.clone())).collect();
    written_into(&dirs, root, written)
}

/// written_assets over hosted games' (id, folder).
fn written_into(dirs: &[(String, std::path::PathBuf)], root: &std::path::Path, written: &[String]) -> Vec<String> {
    let real = |p: &std::path::Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let dirs: Vec<(&String, std::path::PathBuf)> = dirs.iter().map(|(id, d)| (id, real(&d.join("assets")))).collect();
    let mut out = Vec::new();
    for p in written {
        if p.starts_with("assets/") {
            out.push(p.clone());
        }
        let full = real(&root.join(p));
        for (id, assets) in &dirs {
            if let Ok(rest) = full.strip_prefix(assets) {
                out.push(format!("assets/{}{}", gay_render::draw::scope_prefix(id), rest.to_string_lossy().replace('\\', "/")));
            }
        }
    }
    out
}

#[cfg(test)]
#[test]
fn writes_into_a_hosted_games_assets_name_its_sprites() {
    let tmp = std::env::temp_dir().join(format!("gay-written-{}", std::process::id()));
    std::fs::create_dir_all(tmp.join("play/assets")).unwrap();
    std::fs::write(tmp.join("play/assets/hero.png"), b"x").unwrap();
    let dirs = vec![("play".to_string(), tmp.join("play")), ("other".to_string(), tmp.join("other"))];
    let got = written_into(&dirs, &tmp, &["play/assets/hero.png".into(), "assets/own.png".into(), "notes.txt".into()]);
    assert_eq!(got, vec![format!("assets/{}hero.png", gay_render::draw::scope_prefix("play")), "assets/own.png".to_string()]);
    std::fs::remove_dir_all(&tmp).unwrap();
}

/// Before an update of a game that hosts games (src/host.rs): give the
/// renderer their views, put input.games in the input (a replayed input
/// keeps its own), and return where the view on screen shows each game.
pub(crate) fn host_before(hosts: &mut host::Hosts, game: &mut Game, gpu: Option<&mut gay_render::gpu::Gpu>, input: &mut Value) -> Vec<gay_render::draw::Placement> {
    // init's game effects (init has no input to answer them in before now).
    if !game.init_games.is_empty() && game.net.is_null() {
        for e in std::mem::take(&mut game.init_games) {
            hosts.effect(&e);
        }
    }
    if !hosts.used {
        return Vec::new();
    }
    if let Some(g) = gpu {
        hosts.sync(g);
    }
    let status = hosts.status();
    if input.is_object() && input.get("games").is_none() {
        input["games"] = status;
    }
    hosts.open_held(input);
    gay_render::draw::viewports(game.view.nodes(), hosts.views())
}

/// After it: carry out its `game` effects, then advance the playing games
/// by its dt, with their share of its input.
pub(crate) fn host_after(hosts: &mut host::Hosts, game: &Game, gpu: Option<&mut gay_render::gpu::Gpu>, input: &Value, fx: &[Value], places: &[gay_render::draw::Placement]) {
    let mut fx = fx.iter().filter(|e| host::Hosts::is_effect(e)).peekable();
    if fx.peek().is_some() && !game.net.is_null() {
        // Each machine would start its own processes; not in lockstep.
        gay_formats::note!("[host] online games can't host games");
        return;
    }
    for e in fx {
        hosts.effect(e);
    }
    if !hosts.used {
        return;
    }
    let dt = input.get("dt").and_then(Value::as_f64).unwrap_or(0.0);
    match gpu {
        Some(g) => {
            hosts.sync(g);
            hosts.advance(input, dt, places, &mut |id, picks| g.pick_hosted(id, picks));
        }
        None => {
            let views = hosts.views().clone();
            hosts.advance(input, dt, places, &mut |id, picks| match views.get(id) {
                Some(v) => gay_render::draw::pick_hosted(&mut gay_render::draw::NoTextures, v, id, 1.0, picks),
                None => json!({}),
            });
        }
    }
}

pub(crate) fn set_fullscreen(w: &dyn Window, on: bool) {
    w.set_fullscreen(on.then_some(winit::monitor::Fullscreen::Borderless(None)));
}

//------------------------------------------------------------------ online

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_log_says_what_went_wrong_without_the_values() {
        let fx = [json!({"sparkle": "a-secret-value"}), json!({"open": "ftp://a-secret-address"}), json!({"image-drop": 7})];
        assert!(apply_effects(None, &fx, None, &mut Audio::silent(), None, None, None, false));
        let log = gay_core::notes::log_text();
        for line in ["unknown effect: sparkle\n", "[open] refused an address", "image-drop wants a name, not 7\n"] {
            assert!(log.contains(line), "{line:?} in {log}");
        }
        assert!(!log.contains("a-secret"), "{log}");
    }
}
