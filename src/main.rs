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
mod gpu;
mod save;
mod testrun;
mod ys;

use anyhow::{bail, Context, Result};
use audio::Audio;
use game::Game;
use save::Saves;
use serde_json::{json, Value};
use std::collections::{BTreeSet, VecDeque};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{Window, WindowId};

//------------------------------------------------------------------- input

#[derive(Default)]
struct Input {
    held: BTreeSet<String>,
    pressed: BTreeSet<String>,
    released: BTreeSet<String>,
    mouse: (f32, f32),
    mouse_down: bool,
    mouse_pressed: bool,
}

impl Input {
    fn to_json(&self, dt: f64, tick: u64) -> Value {
        let set = |s: &BTreeSet<String>| Value::Object(s.iter().map(|k| (k.clone(), Value::Bool(true))).collect());
        json!({
            "dt": dt,
            "tick": tick,
            "keys": set(&self.held),
            "pressed": set(&self.pressed),
            "released": set(&self.released),
            "mouse": {"x": self.mouse.0, "y": self.mouse.1, "down": self.mouse_down, "pressed": self.mouse_pressed},
        })
    }
    fn has_edge(&self) -> bool {
        !self.pressed.is_empty() || self.mouse_pressed
    }
    fn clear_edges(&mut self) {
        self.pressed.clear();
        self.released.clear();
        self.mouse_pressed = false;
    }
}

fn key_name(code: KeyCode) -> Option<String> {
    use KeyCode::*;
    let s = match code {
        ArrowLeft => "left",
        ArrowRight => "right",
        ArrowUp => "up",
        ArrowDown => "down",
        Space => "space",
        Enter | NumpadEnter => "enter",
        Escape => "escape",
        Tab => "tab",
        Backspace => "backspace",
        ShiftLeft | ShiftRight => "shift",
        ControlLeft | ControlRight => "ctrl",
        AltLeft | AltRight => "alt",
        _ => {
            let dbg = format!("{code:?}");
            if let Some(k) = dbg.strip_prefix("Key") {
                return Some(k.to_lowercase());
            }
            if let Some(d) = dbg.strip_prefix("Digit") {
                return Some(d.to_string());
            }
            return None;
        }
    };
    Some(s.to_string())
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
    last: Instant,
    acc: f64,
    last_reload_check: Instant,
    record: Option<std::fs::File>,
    replay: Option<VecDeque<Value>>,
    reported_error: Option<String>,
    dev: devtools::Devtools,
    audio: Audio,
}

impl App {
    fn tick_once(&mut self, input: Value) {
        if let Some(f) = &mut self.record {
            let _ = writeln!(f, "{input}");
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
                }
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
        let logical = (self.game.config.width, self.game.config.height);
        let Some(w) = &mut self.win else { return };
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
        let scale = gpu::viewport(size, logical)[2] / logical.0 as f32;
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
            .with_inner_size(winit::dpi::LogicalSize::new(cfg.width, cfg.height));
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
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if let PhysicalKey::Code(code) = event.physical_key {
                    if self.dev_key(code, event.state, event.repeat) {
                        return;
                    }
                }
                if event.repeat && self.game.config.tick_rate != 0 {
                    return;
                }
                if let PhysicalKey::Code(code) = event.physical_key {
                    if let Some(k) = key_name(code) {
                        match event.state {
                            ElementState::Pressed => {
                                self.input.held.insert(k.clone());
                                self.input.pressed.insert(k);
                            }
                            ElementState::Released => {
                                self.input.held.remove(&k);
                                self.input.released.insert(k);
                            }
                        }
                    }
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                if let Some(w) = &self.win {
                    let logical = (self.game.config.width, self.game.config.height);
                    let [vx, vy, vw, vh] = gpu::viewport((w.surface_config.width, w.surface_config.height), logical);
                    self.input.mouse = (
                        (position.x as f32 - vx) / vw * logical.0 as f32,
                        (position.y as f32 - vy) / vh * logical.1 as f32,
                    );
                }
            }
            WindowEvent::MouseInput { state, button: MouseButton::Left, .. } if !self.dev.paused => {
                self.input.mouse_down = state == ElementState::Pressed;
                if self.input.mouse_down {
                    self.input.mouse_pressed = true;
                }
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
        last: Instant::now(),
        acc: 0.0,
        last_reload_check: Instant::now(),
        record,
        audio: if args.cmd == "replay" || args.mute { Audio::silent() } else { Audio::open(args.dir.join("assets")) },
        replay,
        reported_error: None,
        dev: Default::default(),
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
    let size = (game.config.width, game.config.height);
    let ticks = args.ticks.unwrap_or(inputs.len() as u64);
    let dt = if game.config.tick_rate == 0 { 0.0 } else { 1.0 / game.config.tick_rate as f64 };
    let save = |gpu: &mut gpu::Gpu, game: &Game, path: &Path| -> Result<()> {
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
        save(&mut gpu, &game, &numbered(0))?;
    }
    for t in 1..=ticks {
        if game.error.is_some() {
            break;
        }
        let mut input = inputs.pop_front().unwrap_or_else(|| json!({}));
        if let Value::Object(m) = &mut input {
            m.entry("dt").or_insert(json!(dt));
            m.insert("tick".into(), json!(game.tick));
            for k in ["keys", "pressed", "released"] {
                m.entry(k).or_insert(json!({}));
            }
            m.entry("mouse").or_insert(json!({"x": 0, "y": 0, "down": false, "pressed": false}));
        }
        let fx = game.update(&input);
        apply_effects(&fx, None, &mut audio);
        if args.at.contains(&t) {
            save(&mut gpu, &game, &numbered(t))?;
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
    save(&mut gpu, &game, &out)
}
