//! GAY Engine: write 2D games in YAMLScript; the engine renders with wgpu.
//!
//!   gay-engine run  <game-dir> [--seed N] [--record FILE] [--mute]
//!   gay-engine replay <game-dir> <FILE>
//!   gay-engine bundle <game-dir> --out DIR|FILE.zip [--web]
//!   gay-engine shot <game-dir> --out FILE.png [--input FILE] [--ticks N] [--at T1,T2,..] [--seed N] [--state FILE.json] [--saves DIR]
//!   gay-engine test <game-dir> [NAME]

mod audio;
mod bundle;
mod devtools;
mod draw;
mod fonts;
mod game;
mod gamepad;
mod gpu;
mod input;
mod mesh;
mod save;
mod testrun;
mod ys;

use anyhow::{bail, Context, Result};
use audio::Audio;
use game::Game;
use input::Input;
use save::Saves;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::event::{ElementState, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{Window, WindowId};

/// The logical size an input was made for: its `screen`, when it has one.
fn input_screen(input: &Value) -> Option<(u32, u32)> {
    let s = input.get("screen")?;
    let dim = |k: &str| s.get(k).and_then(Value::as_u64).filter(|&n| n > 0).map(|n| n as u32);
    Some((dim("width")?, dim("height")?))
}

//----------------------------------------------------------------- effects

/// Perform effects returned by update. Returns false if the game asked to quit.
fn apply_effects(fx: &[Value], window: Option<&Window>, audio: &mut Audio) -> bool {
    let mut keep = true;
    for e in fx {
        if e.get("sound").is_some_and(Value::is_string) {
            audio.sound(e);
        } else if e.get("music").is_some() {
            audio.music(e);
        } else if let Some(m) = e.get("log") {
            println!("[log] {}", m.as_str().map(str::to_string).unwrap_or_else(|| m.to_string()));
        } else if let Some(t) = e.get("title").and_then(Value::as_str) {
            if let Some(w) = window {
                w.set_title(t);
            }
        } else if let Some(f) = e.get("fullscreen") {
            if let Some(w) = window {
                let on = match f {
                    Value::Bool(b) => *b,
                    _ => w.fullscreen().is_none(), // "toggle" (or anything else)
                };
                set_fullscreen(w, on);
            }
        } else if e.get("save").is_some() {
            // Game::update handles saves; nothing to do here.
        } else if e.get("quit").is_some() {
            keep = false;
        } else {
            eprintln!("unknown effect: {e}");
        }
    }
    keep
}

fn set_fullscreen(w: &Window, on: bool) {
    w.set_fullscreen(on.then_some(winit::window::Fullscreen::Borderless(None)));
}

//------------------------------------------------------------------ window

struct Win {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    surface_config: wgpu::SurfaceConfiguration,
    gpu: gpu::Gpu,
}

struct App {
    game: Game,
    instance: wgpu::Instance,
    win: Option<Win>,
    input: Input,
    gamepads: gamepad::Gamepads,
    last: Instant,
    acc: f64,
    last_reload_check: Instant,
    record: Option<std::fs::File>,
    replay: Option<VecDeque<Value>>,
    reported_error: Option<String>,
    dev: devtools::Devtools,
    audio: Audio,
    /// For a resizable game: the logical size of the last update's input,
    /// so the frame matches the state (replays keep the recorded size).
    screen: Option<(u32, u32)>,
    /// `fullscreen` from config, to notice it changing on reload.
    cfg_fullscreen: bool,
}

impl App {
    /// The logical canvas size: the configured one, or for a resizable game
    /// the size the last update saw.
    fn logical(&self) -> (u32, u32) {
        match self.screen {
            Some(s) if self.game.config.resizable => s,
            _ => (self.game.config.width, self.game.config.height),
        }
    }

    /// Recompute the window's logical size (resizable games), so the next
    /// update sees it.
    fn update_screen(&mut self) {
        let Some(w) = &self.win else { return };
        let cfg = &self.game.config;
        let screen = cfg.resizable.then(|| {
            let size = (w.surface_config.width, w.surface_config.height);
            gpu::resized_logical(size, (cfg.width, cfg.height), cfg.scale, w.window.scale_factor())
        });
        if screen != self.input.screen {
            self.input.screen = screen;
            self.input.resized = screen.is_some();
        }
    }

    fn tick_once(&mut self, input: Value) {
        if let Some(f) = &mut self.record {
            let _ = writeln!(f, "{input}");
        }
        if let Some(s) = input_screen(&input) {
            self.screen = Some(s);
        }
        let started = Instant::now();
        let tick = self.game.tick;
        let fx = self.game.update(&input);
        self.dev.timed_tick(started.elapsed(), self.game.ys_time);
        if self.game.tick != tick {
            self.dev_snapshot(Some(input));
        }
        let window = self.win.as_ref().map(|w| w.window.as_ref());
        if !apply_effects(&fx, window, &mut self.audio) {
            std::process::exit(0);
        }
    }

    fn step(&mut self) {
        let now = Instant::now();
        let elapsed = (now - self.last).as_secs_f64().min(0.25);
        self.last = now;

        if now - self.last_reload_check > Duration::from_millis(300) {
            self.last_reload_check = now;
            if self.game.poll_reload() {
                println!("[reload] main.ys");
                self.audio.reload();
                if let Some(w) = &mut self.win {
                    w.gpu.reload_assets();
                    w.window.set_title(&self.game.config.title);
                    if self.game.config.fullscreen != self.cfg_fullscreen {
                        set_fullscreen(&w.window, self.game.config.fullscreen);
                    }
                }
                self.cfg_fullscreen = self.game.config.fullscreen;
                self.update_screen();
            }
        }
        if self.game.error.is_some() {
            if self.game.error != self.reported_error {
                eprintln!("{}", self.game.error.as_deref().unwrap_or(""));
                self.reported_error = self.game.error.clone();
            }
            return;
        }
        self.reported_error = None;
        self.gamepads.poll(&mut self.input.pads);
        if self.dev.paused {
            return;
        }

        let rate = self.game.config.tick_rate;
        if self.replay.is_some() {
            // Replays feed recorded inputs at the game's own pace
            // (turn-based recordings advance about 4 turns per second).
            self.acc += elapsed;
            let per = if rate == 0 { 0.25 } else { 1.0 / rate as f64 };
            while self.acc >= per {
                self.acc -= per;
                let Some(inp) = self.replay.as_mut().and_then(|q| q.pop_front()) else { break };
                self.tick_once(inp);
            }
            return;
        }
        if rate == 0 {
            // Turn-based: one update per input event.
            if self.input.has_edge() {
                let inp = self.input.to_json(0.0, self.game.tick);
                self.input.clear_edges();
                self.tick_once(inp);
            }
            return;
        }
        let dt = 1.0 / rate as f64;
        self.acc += elapsed;
        let mut steps = 0;
        while self.acc >= dt && steps < 5 {
            let inp = self.input.to_json(dt, self.game.tick);
            self.input.clear_edges();
            self.tick_once(inp);
            self.acc -= dt;
            steps += 1;
        }
        if steps == 5 {
            self.acc = 0.0; // falling behind: drop time rather than spiral
        }
    }

    fn redraw(&mut self) {
        let logical = self.logical();
        let Some(w) = &mut self.win else { return };
        w.gpu.scaling = self.game.config.scale;
        let frame = match w.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t) | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
            _ => {
                w.surface.configure(&w.gpu.device, &w.surface_config);
                return;
            }
        };
        let view = frame.texture.create_view(&Default::default());
        let size = (w.surface_config.width, w.surface_config.height);
        for p in w.gpu.set_shaders(&self.game.shaders) {
            eprintln!("{p}");
        }
        w.gpu.time = self.game.time();
        self.dev.frame();
        let scale = gpu::viewport(size, logical, w.gpu.scaling)[2] / logical.0 as f32;
        let ui = w.window.scale_factor().round().max(1.0) as f32;
        let state = self.dev.wants_state(self.game.tick).then(|| self.game.state().clone());
        w.gpu.hud = self.dev.hud(state.as_ref(), self.game.tick, &self.game.view, logical, scale, ui);
        let problems = w.gpu.render(
            &view,
            size,
            logical,
            self.game.config.background,
            &self.game.view,
            self.game.error.as_deref(),
        );
        for p in problems.iter().take(3) {
            eprintln!("draw: {p}");
        }
        w.gpu.queue.present(frame);
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.win.is_some() {
            return;
        }
        let cfg = &self.game.config;
        let attrs = Window::default_attributes()
            .with_title(&cfg.title)
            .with_inner_size(winit::dpi::LogicalSize::new(cfg.width as f64 * cfg.zoom, cfg.height as f64 * cfg.zoom))
            .with_fullscreen(cfg.fullscreen.then_some(winit::window::Fullscreen::Borderless(None)));
        self.cfg_fullscreen = cfg.fullscreen;
        let window = Arc::new(el.create_window(attrs).expect("create window"));
        let surface = self.instance.create_surface(window.clone()).expect("create surface");
        let (gpu, adapter) =
            pollster::block_on(gpu::Gpu::new(&self.instance, Some(&surface), None, self.game.dir.join("assets")))
                .expect("init GPU");
        let size = window.inner_size();
        let mut surface_config = surface
            .get_default_config(&adapter, size.width.max(1), size.height.max(1))
            .expect("surface not supported by adapter");
        surface_config.format = gpu.format;
        surface.configure(&gpu.device, &surface_config);
        self.last = Instant::now();
        self.win = Some(Win { window, surface, surface_config, gpu });
        self.update_screen();
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::Resized(size) => {
                if let Some(w) = &mut self.win {
                    w.surface_config.width = size.width.max(1);
                    w.surface_config.height = size.height.max(1);
                    w.surface.configure(&w.gpu.device, &w.surface_config);
                }
                self.update_screen();
            }
            WindowEvent::ScaleFactorChanged { .. } => self.update_screen(),
            WindowEvent::KeyboardInput { event, .. } => {
                if let PhysicalKey::Code(code) = event.physical_key {
                    // F11 or Alt+Enter toggles fullscreen; the game never sees it.
                    let alt_enter = code == KeyCode::Enter && self.input.held.contains("alt");
                    if code == KeyCode::F11 || alt_enter {
                        if let (Some(w), ElementState::Pressed, false) = (&self.win, event.state, event.repeat) {
                            set_fullscreen(&w.window, w.window.fullscreen().is_none());
                        }
                        return;
                    }
                    if self.dev_key(code, event.state, event.repeat) {
                        return;
                    }
                }
                if event.state == ElementState::Pressed {
                    if let Some(t) = &event.text {
                        self.input.type_text(t);
                    }
                }
                if let Some(k) = match event.physical_key {
                    PhysicalKey::Code(code) => input::key_name(code),
                    _ => None,
                } {
                    match event.state {
                        ElementState::Pressed => {
                            self.input.key_press(k, event.repeat, self.game.config.tick_rate == 0)
                        }
                        ElementState::Released => self.input.key(k, false),
                    }
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                if let Some(w) = &self.win {
                    let logical = self.logical();
                    let size = (w.surface_config.width, w.surface_config.height);
                    let [vx, vy, vw, vh] = gpu::viewport(size, logical, self.game.config.scale);
                    self.input.mouse = (
                        (position.x as f32 - vx) / vw * logical.0 as f32,
                        (position.y as f32 - vy) / vh * logical.1 as f32,
                    );
                }
            }
            WindowEvent::MouseInput { state, button, .. } if !self.dev.paused => {
                if let Some(b) = input::mouse_button_name(button) {
                    self.input.key(b.into(), state == ElementState::Pressed);
                }
            }
            WindowEvent::MouseWheel { delta, .. } if !self.dev.paused => {
                // In lines, +y down. Touchpads report pixels: ~20 per line.
                let (x, y) = match delta {
                    MouseScrollDelta::LineDelta(x, y) => (x, -y),
                    MouseScrollDelta::PixelDelta(p) => (p.x as f32 / 20.0, -p.y as f32 / 20.0),
                };
                self.input.scroll(x, y);
            }
            WindowEvent::RedrawRequested => {
                self.step();
                self.redraw();
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, _el: &ActiveEventLoop) {
        if let Some(w) = &self.win {
            w.window.request_redraw();
        }
    }
}

//--------------------------------------------------------------- recording

/// Recording format (JSON lines): first line {"seed": N, "saves": {...}}, then
/// one input per update. "saves" holds the save slots the game started with.
fn read_recording(path: &Path) -> Result<(u64, Saves, VecDeque<Value>)> {
    let f = std::fs::File::open(path).with_context(|| format!("opening {}", path.display()))?;
    let mut lines = std::io::BufReader::new(f).lines();
    let head: Value = serde_json::from_str(&lines.next().context("empty recording")??)?;
    let seed = head.get("seed").and_then(Value::as_u64).context("recording header needs a seed")?;
    let saves = Saves::memory(head.get("saves").and_then(Value::as_object).cloned().unwrap_or_default());
    let mut inputs = VecDeque::new();
    for l in lines {
        let l = l?;
        if !l.trim().is_empty() {
            inputs.push_back(serde_json::from_str(&l).with_context(|| format!("bad input line: {l}"))?);
        }
    }
    Ok((seed, saves, inputs))
}

//--------------------------------------------------------------------- CLI

struct Args {
    cmd: String,
    dir: PathBuf,
    seed: Option<u64>,
    record: Option<PathBuf>,
    input: Option<PathBuf>,
    out: Option<PathBuf>,
    ticks: Option<u64>,
    at: Vec<u64>,
    state: Option<PathBuf>,
    saves: Option<PathBuf>,
    /// `test`: only run test files whose name contains this.
    filter: Option<String>,
    mute: bool,
}

fn parse_args() -> Result<Args> {
    let mut it = std::env::args().skip(1);
    let usage = "usage:\n  gay-engine run <game-dir> [--seed N] [--record FILE] [--mute]\n  gay-engine replay <game-dir> <FILE>\n  gay-engine shot <game-dir> --out FILE.png [--input FILE] [--ticks N] [--at T1,T2] [--seed N] [--state FILE.json] [--saves DIR]\n  gay-engine test <game-dir> [NAME]\n  gay-engine bundle <game-dir> --out DIR|FILE.zip [--web]";
    let cmd = it.next().context(usage)?;
    let dir = PathBuf::from(it.next().context(usage)?);
    let mut a = Args { cmd, dir, seed: None, record: None, input: None, out: None, ticks: None, at: vec![], state: None, saves: None, filter: None, mute: false };
    while let Some(flag) = it.next() {
        if flag == "--mute" {
            a.mute = true;
            continue;
        }
        let mut val = || it.next().with_context(|| format!("{flag} needs a value"));
        match flag.as_str() {
            "--seed" => a.seed = Some(val()?.parse()?),
            "--record" => a.record = Some(val()?.into()),
            "--input" => a.input = Some(val()?.into()),
            "--out" => a.out = Some(val()?.into()),
            "--ticks" => a.ticks = Some(val()?.parse()?),
            "--state" => a.state = Some(val()?.into()),
            "--saves" => a.saves = Some(val()?.into()),
            "--at" => a.at = val()?.split(',').map(|s| s.trim().parse()).collect::<Result<_, _>>()?,
            other if a.cmd == "replay" && a.input.is_none() => a.input = Some(other.into()),
            other if a.cmd == "test" && a.filter.is_none() => a.filter = Some(other.into()),
            other => bail!("unknown argument {other}\n{usage}"),
        }
    }
    Ok(a)
}

fn time_seed() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1)
        % 2147483648
}

fn main() -> Result<()> {
    if std::env::args().nth(1).as_deref() == Some("bundle") {
        return bundle::run(std::env::args().skip(2));
    }
    // A bundle made by `gay-engine bundle` starts its game with no arguments.
    if std::env::args().len() == 1 {
        if let Some(dir) = bundle::bundled_game() {
            let a = Args { cmd: "run".into(), dir, seed: None, record: None, input: None, out: None, ticks: None, at: vec![], state: None, saves: None, filter: None, mute: false };
            return run_window(a);
        }
    }
    let args = parse_args()?;
    match args.cmd.as_str() {
        "run" | "replay" => run_window(args),
        "shot" => shot(args),
        "test" => {
            if !testrun::run(&args.dir, args.filter.as_deref())? {
                std::process::exit(1);
            }
            Ok(())
        }
        other => bail!("unknown command {other}"),
    }
}

fn run_window(args: Args) -> Result<()> {
    let (seed, saves, replay) = match (&args.cmd[..], &args.input) {
        ("replay", Some(p)) => {
            let (s, saves, q) = read_recording(p)?;
            (s, saves, Some(q))
        }
        ("replay", None) => bail!("replay needs a recording file"),
        _ => (args.seed.unwrap_or_else(time_seed), Saves::open(&args.dir.join("saves"))?, None),
    };
    let start_saves = saves.slots.clone();
    let game = Game::open(&args.dir, seed, saves)?;
    println!("GAY Engine: {} (seed {seed}, libys {})", game.config.title, game.libys_path().display());
    let record = match &args.record {
        Some(p) => {
            let mut f = std::fs::File::create(p)?;
            writeln!(f, "{}", json!({"seed": seed, "saves": start_saves}))?;
            Some(f)
        }
        None => None,
    };
    let event_loop = EventLoop::new()?;
    let mut app = App {
        game,
        instance: gpu::instance(),
        win: None,
        input: Input::default(),
        gamepads: gamepad::Gamepads::open(),
        last: Instant::now(),
        acc: 0.0,
        last_reload_check: Instant::now(),
        record,
        audio: if args.cmd == "replay" || args.mute { Audio::silent() } else { Audio::open(args.dir.join("assets")) },
        replay,
        reported_error: None,
        dev: Default::default(),
        screen: None,
        cfg_fullscreen: false,
    };
    app.game.history = devtools::HISTORY;
    app.dev_snapshot(None);
    event_loop.run_app(&mut app)?;
    Ok(())
}

/// Headless: run the game on recorded (or empty) input and save PNG frames.
fn shot(args: Args) -> Result<()> {
    let (seed, mut saves, mut inputs) = match &args.input {
        Some(p) => read_recording(p)?,
        None => (args.seed.unwrap_or(1), Saves::default(), VecDeque::new()),
    };
    let seed = args.seed.unwrap_or(seed);
    if let Some(d) = &args.saves {
        saves = Saves::memory(Saves::read_dir(d)?);
    }
    let out = args.out.clone().context("shot needs --out FILE.png")?;
    let mut game = Game::open(&args.dir, seed, saves)?;
    let mut audio = Audio::silent();
    let instance = gpu::instance();
    let (mut gpu, _) = pollster::block_on(gpu::Gpu::new(&instance, None, None, args.dir.join("assets")))?;
    let mut size = (game.config.width, game.config.height);
    let ticks = args.ticks.unwrap_or(inputs.len() as u64);
    let dt = if game.config.tick_rate == 0 { 0.0 } else { 1.0 / game.config.tick_rate as f64 };
    let save = |gpu: &mut gpu::Gpu, game: &Game, size: (u32, u32), path: &Path| -> Result<()> {
        for p in gpu.set_shaders(&game.shaders) {
            eprintln!("{p}");
        }
        gpu.time = game.time();
        let img = gpu.render_to_image(size, game.config.background, &game.view, game.error.as_deref())?;
        img.save(path)?;
        println!("saved {} (tick {})", path.display(), game.tick);
        Ok(())
    };
    let numbered = |t: u64| {
        let stem = out.file_stem().and_then(|s| s.to_str()).unwrap_or("shot");
        out.with_file_name(format!("{stem}-{t:05}.png"))
    };
    let started = Instant::now();
    if args.at.contains(&0) {
        save(&mut gpu, &game, size, &numbered(0))?;
    }
    for t in 1..=ticks {
        if game.error.is_some() {
            break;
        }
        let mut input = inputs.pop_front().unwrap_or_else(|| json!({}));
        if let Value::Object(m) = &mut input {
            m.entry("dt").or_insert(json!(dt));
            m.insert("tick".into(), json!(game.tick));
            for k in ["keys", "pressed", "released", "repeated"] {
                m.entry(k).or_insert(json!({}));
            }
            // Fill each missing mouse field, so hand-written and older input
            // files have the same shape as a live run.
            let mouse = m.entry("mouse").or_insert(json!({}));
            if let Value::Object(mm) = mouse {
                for (k, v) in [("x", json!(0)), ("y", json!(0)), ("down", json!(false)), ("pressed", json!(false)),
                    ("released", json!(false)), ("wheel", json!(0)), ("wheel-x", json!(0))]
                {
                    mm.entry(k).or_insert(v);
                }
            }
            m.entry("text").or_insert(json!(""));
            m.entry("pads").or_insert(json!([]));
        }
        if let Some(s) = input_screen(&input).filter(|_| game.config.resizable) {
            size = s; // a resizable game renders at the size its input saw
        }
        let fx = game.update(&input);
        apply_effects(&fx, None, &mut audio);
        if args.at.contains(&t) {
            save(&mut gpu, &game, size, &numbered(t))?;
        }
    }
    if let Some(e) = &game.error {
        eprintln!("{e}");
    }
    let el = started.elapsed();
    if game.tick > 0 {
        println!("{} updates in {:.2?} ({:.1} ms/update)", game.tick, el, el.as_secs_f64() * 1000.0 / game.tick as f64);
    }
    if let Some(p) = &args.state {
        std::fs::write(p, serde_json::to_string_pretty(game.state())?)?;
    }
    save(&mut gpu, &game, size, &out)
}
