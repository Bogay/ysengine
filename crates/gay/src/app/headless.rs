//! Running without a window: `gay shot`, test steps and profiles.

use super::*;
use gay_core::{memprof, packs, profiler};

/// A game running headless on recorded (or empty) input, for `shot` and
/// `movie`: one update per `step`, pixels on demand from `render`.
pub(crate) struct Headless {
    pub game: Game,
    pub(crate) gpu: gay_render::gpu::Gpu,
    pub(crate) hosts: host::Hosts,
    /// Silent, but `movie` swaps in [`Audio::offline`] for its soundtrack.
    pub audio: Audio,
    pub(crate) size: (u32, u32),
    pub(crate) inputs: VecDeque<Value>,
    /// The inputs after `inputs`, some at a time (never none), when all of them
    /// at once would take too much memory (a take's movie).
    pub(crate) more: Option<Box<dyn FnMut() -> Option<VecDeque<Value>>>>,
    /// Each update's times (no frames: nothing is shown between them).
    pub frames: gay_ys_host::frames::FrameHistory,
    /// The last update's input, with every answer it got, and its effects (`gay mcp`).
    pub(crate) last: (Value, Vec<Value>),
}

impl Headless {
    /// Open the game in `args.dir` with the recording in `--input` (its seed,
    /// saves and net header), `--seed` and `--saves` on top.
    pub(crate) fn open(args: &Args) -> Result<Headless> {
        let recording = args.input.as_deref().map(read_recording).transpose()?;
        let (seed, mut saves, net_env, inputs) = match &recording {
            Some(r) => (r.seed, r.saves.clone(), r.net.clone(), r.inputs.clone()),
            None => (args.seed.unwrap_or(1), Saves::default(), Value::Null, VecDeque::new()),
        };
        let seed = args.seed.unwrap_or(seed);
        if let Some(d) = &args.saves {
            saves = Saves::memory(Saves::read_dir(d)?);
        }
        let mut game = Game::open_net(&args.dir, seed, saves, net_env)?;
        if let Some(r) = &recording {
            r.check(&game);
            game.recorded = true;
            game.sources.replaying();
            game.notify.replaying();
        }
        if args.profile {
            game.profile(true);
        }
        if args.prof.trace.is_some() {
            game.profile_trace(true);
        }
        // Pictures to compare draw every particle, whatever the game's config.
        Headless::with_game(game, inputs, args.vfx_quality.unwrap_or(1.0))
    }

    /// `game`, already open, on `inputs`, drawn at `vfx_quality` (a hosted
    /// game's `movie`: src/host/child.rs).
    pub(crate) fn with_game(mut game: Game, inputs: VecDeque<Value>, vfx_quality: f64) -> Result<Headless> {
        let instance = gay_render::gpu::instance();
        let (mut gpu, _) = pollster::block_on(gay_render::gpu::Gpu::new(&instance, None, None, packs::GameAssets::of(&game.dir)))?;
        // As a window does: init's meshes exist before tick 0 is drawn.
        for e in game.take_init_meshes() {
            gpu.made_effect(&e);
        }
        gpu.vfx_quality = vfx_quality;
        let size = (game.config.width, game.config.height);
        let mut hosts = host::Hosts::new(game.seed);
        hosts.game_dir = Some(game.dir.clone());
        hosts.mute = true;
        hosts.wait = true;
        let mut frames = gay_ys_host::frames::FrameHistory::default();
        frames.set_rate(game.config.tick_rate);
        Ok(Headless { game, gpu, hosts, audio: Audio::silent(), size, inputs, more: None, frames, last: Default::default() })
    }

    /// For `bench --gpu`: the game in `dir` on the recording `input`.
    pub(crate) fn for_bench(dir: &Path, input: Option<PathBuf>) -> Result<Headless> {
        let a = Args { cmd: "shot".into(), dir: dir.to_path_buf(), test: Default::default(), seed: None, record: None, input, out: None, ticks: None, at: vec![], state: None, saves: None, filter: None, mute: true, web: false, renderer: None, settle: None, net: None, watch: false, players: 0, delay: None, netcode: None, relay: None, meta: Default::default(), editor: None, cmds: None, profile: false, history: None, locale: None, movie: Default::default(), vfx_quality: None, strip: Default::default(), prof: Default::default(), secrets: None, servers: vec![], params: vec![], sandboxed: false, allow: Default::default(), remote: None, wallpaper: Default::default() };
        Headless::open(&a)
    }

    /// How many recorded inputs are left (of those read so far; 0 only at the end).
    pub fn left(&self) -> usize {
        self.inputs.len()
    }

    /// One update on the next recorded input (an empty one when they ran
    /// out). False, without updating, once the game has stopped on an error.
    pub fn step(&mut self) -> bool {
        if self.game.error.is_some() {
            return false;
        }
        // A `feedback` canvas builds its picture tick by tick, also at the ticks not saved.
        if self.game.view.nodes().any(gay_render::draw::has_feedback) {
            self.ready_gpu();
            self.gpu.advance_canvases(self.size, self.game.view.nodes());
            let _ = self.gpu.device.poll(wgpu::PollType::wait_indefinitely());
        }
        let (game, hosts) = (&mut self.game, &mut self.hosts);
        let mut input = self.inputs.pop_front().unwrap_or_else(|| json!({}));
        if self.inputs.is_empty()
            && let Some(next) = self.more.as_mut().and_then(|m| m())
        {
            self.inputs = next;
        }
        // The rate may change (a tick-rate effect); recorded inputs carry their dt.
        let dt = if game.config.tick_rate == 0 { 0.0 } else { 1.0 / game.config.tick_rate as f64 };
        gay_render::host_input::fill_input(&mut input, dt, game.tick);
        // Recorded input keeps the music and the levels it was recorded with;
        // older recordings and hand-written input get the update-time
        // position, and the levels of `movie`'s mix (0 without one).
        let music = self.audio.music_state(dt);
        if let (Some(m), Some(o)) = (music, input.as_object_mut())
            && !o.contains_key("music")
        {
            o.insert("music".into(), serde_json::json!(m));
        }
        if let (Some(l), Some(o)) = (self.audio.levels_state(), input.as_object_mut())
            && !o.contains_key("audio")
        {
            o.insert("audio".into(), gay_core::input::levels_json(&l));
        }
        let places = host_before(hosts, game, Some(&mut self.gpu), &mut input);
        answer_picks(game, Some(&mut self.gpu), self.size, &mut input, hosts);
        answer_fs(game, Some(&mut self.gpu), self.size, &mut input);
        game.answer_load(&mut input);
        game.answer_http(&mut input);
        answer_images(game, Some(&mut self.gpu), &input);
        game.answer_sources(&mut input);
        game.answer_notify(&mut input);
        if let Some(s) = input_screen(&input).filter(|_| game.config.resizable) {
            self.size = s; // a resizable game renders at the size its input saw
        }
        let started = Instant::now();
        let fx = game.update(&input);
        host_after(hosts, game, Some(&mut self.gpu), &input, &fx, &places);
        self.frames.set_rate(game.config.tick_rate);
        self.frames.tick(game.tick, started.elapsed().as_secs_f64() * 1000.0, game.ys_time.as_secs_f64() * 1000.0);
        // As a window does: a restart stops the voices, and `at` counts from the tick's nominal time.
        self.audio.game_started(game.starts, &game.config.buses);
        let rate = game.config.tick_rate;
        self.audio.set_tick((rate > 0).then(|| game.tick as f64 / f64::from(rate)));
        apply_effects(Some(&mut self.gpu), &fx, None, &mut self.audio, None, None, None, false);
        video_pictures(game, Some(&mut self.gpu), true);
        self.last = (input, fx);
        true
    }

    /// Hand the renderer the game's shaders, particles, clock and config, before it draws the view.
    fn ready_gpu(&mut self) {
        if self.hosts.used {
            self.hosts.sync(&mut self.gpu);
        }
        for p in self.gpu.set_shaders(&self.hosts.shaders(&self.game.shaders)) {
            gay_formats::note!("{p}");
        }
        self.gpu.set_particles(&self.hosts.particles(&self.game.particles));
        self.gpu.time = self.game.time();
        self.gpu.tick = self.game.tick;
        self.gpu.linear = self.game.config.linear;
        if let Some(p) = self.gpu.set_hdr(self.game.config.hdr) {
            gay_formats::note!("{p}");
        }
        self.gpu.set_font_fallbacks(&self.game.config.font_fallbacks);
    }

    /// The game's picture now, at its logical size.
    pub fn render(&mut self) -> Result<image::RgbaImage> {
        self.render_scaled(1.0)
    }

    /// The game's picture now, drawn at `scale` times its logical size as a
    /// window that big would show it (`shot --scale`).
    pub fn render_scaled(&mut self, scale: f64) -> Result<image::RgbaImage> {
        self.ready_gpu();
        let game = &self.game;
        let px = |n: u32| ((n as f64 * scale).round() as u32).max(1);
        let out = (px(self.size.0), px(self.size.1));
        // A see-through game's shot keeps its alpha (as straight alpha, as PNGs have it).
        self.gpu.transparent = game.config.looks.transparent;
        let mut img = self.gpu.render_to_image_at(self.size, out, game.config.background, game.view.nodes(), game.error.as_deref())?;
        if self.gpu.transparent {
            gay_render::gpu::unpremultiply(&mut img);
        }
        Ok(img)
    }

    /// `--profile`'s table, after the run.
    pub(crate) fn print_profile(&mut self, opts: &profiler::Opts) -> Result<()> {
        let gpu = self.gpu.gpu_time_take(true);
        finish_profile(&mut self.game, opts, Some(gpu), &self.frames)
    }
}

/// Headless: run the game on recorded (or empty) input and save PNG frames.
pub(crate) fn shot(args: Args) -> Result<()> {
    let out = args.out.clone().context("shot needs --out FILE.png")?;
    let scale = args.movie.scale.unwrap_or(1.0);
    anyhow::ensure!(scale > 0.0 && scale.is_finite(), "--scale must be above 0");
    let mut h = Headless::open(&args)?;
    let ticks = args.ticks.unwrap_or(h.left() as u64);
    let save = |h: &mut Headless, path: &Path| -> Result<()> {
        h.render_scaled(scale)?.save(path)?;
        println!("saved {} (tick {})", path.display(), h.game.tick);
        Ok(())
    };
    let numbered = |t: u64| {
        let stem = out.file_stem().and_then(|s| s.to_str()).unwrap_or("shot");
        out.with_file_name(format!("{stem}-{t:05}.png"))
    };
    let started = Instant::now();
    if args.at.contains(&0) {
        save(&mut h, &numbered(0))?;
    }
    for t in 1..=ticks {
        if !h.step() {
            break;
        }
        if args.at.contains(&t) {
            save(&mut h, &numbered(t))?;
        }
    }
    if let Some(e) = &h.game.error {
        gay_formats::note!("{e}");
    }
    let el = started.elapsed();
    if h.game.tick > 0 {
        println!("{} updates in {:.2?} ({:.1} ms/update)", h.game.tick, el, el.as_secs_f64() * 1000.0 / h.game.tick as f64);
    }
    if let Some(p) = &args.state {
        std::fs::write(p, serde_json::to_string_pretty(h.game.state())?)?;
    }
    save(&mut h, &out)?;
    // After the last frame is drawn, so the GPU line counts it.
    if args.profile {
        h.print_profile(&args.prof)?;
    }
    // The picture shows the error; the exit code tells scripts it failed.
    if h.game.error.is_some() {
        bail!("the game stopped with the error above (tick {})", h.game.tick);
    }
    Ok(())
}

/// How many functions `--profile` lists.
pub(crate) const PROFILE_ROWS: usize = 30;

/// After a `--profile` run: print the table (and the GPU's line when a
/// window or GPU drew frames), the frame times and the memory, then write the files `opts` asks for.
pub(crate) fn finish_profile(
    game: &mut Game,
    opts: &profiler::Opts,
    gpu: Option<Option<(f64, u64)>>,
    frames: &gay_ys_host::frames::FrameHistory,
) -> Result<()> {
    let p = game.profile_take_all();
    eprint!("{}", profiler::table(&p.rows, p.ticks, PROFILE_ROWS));
    eprintln!("{}", game.history_line());
    if let Some(g) = gpu {
        eprintln!("{}", profiler::gpu_line(g));
    }
    eprintln!("{}", frames.line());
    let memory = memprof::section(game);
    eprint!("{}", memprof::text(&memory));
    if opts.any() {
        let mut report = profiler::report(profiler::ReportBase {
            runtime: game.runtime_version(),
            profile: &p,
            gpu,
        });
        report.insert("frames".into(), frames.report());
        report.insert("memory".into(), memory);
        profiler::write_files(opts, &game.config.title, &report, &p)?;
    }
    Ok(())
}
