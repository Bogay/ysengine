//! Opening a game: config, sources, plugins, shaders, particles, languages, fonts.

use super::*;

impl Game {
    #[cfg(not(target_arch = "wasm32"))]
    pub fn open(dir: &Path, seed: u64, saves: Saves) -> Result<Game> {
        Game::open_net(dir, seed, saves, Value::Null)
    }

    /// Open a game for online play: init sees `net` as env.net.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn open_net(dir: &Path, seed: u64, saves: Saves, net: Value) -> Result<Game> {
        Game::open_with(dir, seed, saves, net, Value::Null)
    }

    /// Open a game whose init sees `overrides` (`{"scenes": {...},
    /// "prefabs": {...}}`) in place of the files of the same names: a game
    /// hosted by an editor, started from its unsaved scene (crates/gay/src/host.rs).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn open_with(dir: &Path, seed: u64, saves: Saves, net: Value, overrides: Value) -> Result<Game> {
        Game::open_on(Box::new(crate::platform::Native), dir, seed, saves, net, overrides)
    }

    /// `open_with` on another platform than the desktop's (the browser's).
    pub fn open_on(platform: Box<dyn Platform>, dir: &Path, seed: u64, saves: Saves, net: Value, overrides: Value) -> Result<Game> {
        let mut game = Game::new(platform, dir, seed, saves, net)?;
        game.scene_overrides = overrides;
        game.load_source().context("loading game")?;
        if game.error.is_none() {
            game.start();
        }
        Ok(game)
    }

    /// [`Game::read_config`], with config() as it returned it but for its
    /// groups, whose keys are in one flat map (`config_keys::flat`).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn read_flat_config(dir: &Path) -> Result<(Config, Value)> {
        let mut game = Game::new(Box::new(crate::platform::Native), dir, 0, Saves::default(), Value::Null)?;
        game.load_source().context("loading game")?;
        match game.error {
            Some(e) => Err(anyhow::anyhow!("{e}")),
            None => Ok((game.config, crate::config_keys::flat(&game.raw_config))),
        }
    }

    /// The config of the game in `dir`, read by loading its code without
    /// starting it (no init, no plugin programs): `gay bundle` names a
    /// macOS app after it.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn read_config(dir: &Path) -> Result<Config> {
        Game::read_flat_config(dir).map(|(config, _)| config)
    }

    /// Open the editor game in `dir` for `gay edit <root>`: its `fs`
    /// effects work in `root` (writable), and init sees env.edit. On
    /// `platform`: the shell's own, for its dialogs; `editor` answers the
    /// requests only the editor may send (crates/gay-core/src/files.rs `EditorFs`).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn open_edit(platform: Box<dyn Platform>, editor: &'static dyn crate::files::EditorFs, dir: &Path, root: &Path, seed: u64, saves: Saves) -> Result<Game> {
        let mut game = Game::new(platform, dir, seed, saves, Value::Null)?;
        // The editor game has no player folder of its own: user:// paths fail.
        game.files = crate::files::Files::new(root, crate::files::Access::Write);
        game.files.editor = Some(editor);
        let hooks = game.platform.http_hooks();
        (game.files.picked, game.files.pick) = (hooks.picked, hooks.pick);
        game.edit = json!({ "dir": root.to_string_lossy() });
        // A gay-server app: the editor shows its program, not a game.
        if let Some(main) = editor.server_main(root) {
            game.edit["server-app"] = json!({ "main": main });
        } else {
            let offers = editor.offers(dir, root);
            if !offers.is_null() {
                game.edit["offers"] = offers;
            }
        }
        let allow = editor.allow().map_err(|e| anyhow::anyhow!("{e}"))?;
        if !allow.is_null() {
            game.edit["allow"] = allow;
        }
        game.load_source().context("loading the editor")?;
        if game.error.is_none() {
            game.start();
        }
        Ok(game)
    }

    pub(super) fn new(platform: Box<dyn Platform>, dir: &Path, seed: u64, saves: Saves, net: Value) -> Result<Game> {
        let ys = Ys::open()?;
        let mut http = crate::http::Http::default();
        http.transport = platform.http_transport();
        http.note = crate::notes::say;
        http.hooks = platform.http_hooks();
        let notifier = platform.notifier();
        let mut files = crate::files::Files::new(dir, crate::files::Access::Read).with_user(dir.join("user"));
        (files.picked, files.pick) = (http.hooks.picked, http.hooks.pick);
        let game = Game {
            ys,
            platform,
            ysc_keys: YscKeyCache::default(),
            dir: dir.to_path_buf(),
            plugins: Vec::new(),
            packages: Vec::new(),
            pack_overrides: Default::default(),
            stamp: Vec::new(),
            good_stamp: Vec::new(),
            data_stamp: Vec::new(),
            data_error: None,
            data_changed: false,
            config: Config::from_json(&Value::Null),
            raw_config: json!({}),
            first_config: None,
            config_warned: Default::default(),
            scene_overrides: Value::Null,
            params: START_PARAMS.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_default(),
            time_limit: None,
            state_cache: None,
            has_state: false,
            history: 0,
            history_bytes: 0,
            mem: Default::default(),
            kept: VecDeque::new(),
            kept_growth: VecDeque::new(),
            kept_base: 0,
            base_due: 0,
            measure_every: 1,
            measure_skipped: 0,
            last_growth: 0,
            hist_time: Duration::ZERO,
            hist_total: Duration::ZERO,
            next_keep: 0,
            last_kept: None,
            view: View::default(),
            shaders: Value::Null,
            particles: json!({}),
            particles_from: Value::Null,
            particle_edits: json!({}),
            error: None,
            source_map: SourceMap(Vec::new()),
            file_defs: HashMap::new(),
            init_shape: None,
            profiling: false,
            profile_kept: None,
            profile_tick: 0,
            tick: 0,
            seed,
            saves,
            data: Map::new(),
            scenes: Scenes::default(),
            scenes_stamp: Vec::new(),
            scene_error: false,
            scene_edit: None,
            ys_time: Duration::ZERO,
            net,
            catching_up: false,
            lobby: Value::Null,
            physics: Physics::default(),
            physics_history: physics::History::default(),
            videos: crate::videos::Videos::default(),
            videos_history: std::collections::BTreeMap::new(),
            videos_kept_as: HashMap::new(),
            frames: HashMap::new(),
            picks: Vec::new(),
            rate_override: None,
            config_rate: 60,
            init_games: Vec::new(),
            init_late: Vec::new(),
            init_wake: Vec::new(),
            init_page: Vec::new(),
            starts: 0,
            locale_choice: None,
            lang_set: false,
            files,
            fs_requests: Vec::new(),
            load_requests: Vec::new(),
            http,
            sources: crate::plugin_sources::Sources::new(if mode() == "shot" { crate::plugin_sources::Mode::Off } else { crate::plugin_sources::Mode::Quiet }),
            notify: crate::notify::Notify::new(if mode() == "shot" { crate::notify::Mode::Off } else { crate::notify::Mode::Quiet }, notifier),
            fs_events: Map::new(),
            recordings: Default::default(),
            assets_written: Vec::new(),
            dialogs: Default::default(),
            recorded: false,
            secrets_in_memory: false,
            init_secrets: Vec::new(),
            edit: Value::Null,
        };
        Ok(game)
    }

    /// (Re)compile the game's sources (`src/*.ys`, then main.ys) into the
    /// persistent YS runtime.
    pub(super) fn load_source(&mut self) -> Result<()> {
        self.stamp = stamp(&*self.platform, &watched(&*self.platform, &self.dir));
        let (texts, packages) = game_texts(&*self.platform, &self.dir)?;
        crate::packs::set_wanted(&self.dir, (wanted_plugins(&*self.platform, &self.dir).0, packages.clone()));
        // A plugin folder nothing requires doesn't load: say so once a game.
        for name in unused_plugins(&*self.platform, &self.dir) {
            let w = format!("plugins/{name}/ doesn't load: add {name} to config's requires: to turn it on");
            if self.config_warned.insert(w.clone()) {
                crate::note!("warning: {w}");
            }
        }
        self.packages = packages;
        if let Some(e) = plugin_problem(&*self.platform, &self.dir) {
            self.error = Some(e);
            return Ok(());
        }
        // Data files are read with the source, so editing one and then
        // restarting (or hot reloading before init) picks up the change; in a
        // running game poll_data does.
        self.data_stamp = self.stamp_data();
        self.data_error = None;
        match save::read_data(&*self.platform, &self.dir) {
            Ok(d) => {
                self.data_changed |= self.has_state && d != self.data;
                self.data = d;
            }
            Err(e) => {
                self.error = Some(format!("{e:#}"));
                return Ok(());
            }
        }
        if !self.refresh_scenes() {
            return Ok(());
        }
        // The prelude loads first, as its own program under its own name, so
        // an error inside a prelude function names the prelude's line. Then
        // the plugins line, the game's files and the driver; errors report
        // each file's own line numbers.
        self.lang_set = false;
        if let Err(e) = self.ys.eval_named("prelude", &format!("!ys-0\n{PRELUDE}=>: nil\n")) {
            self.error = Some(format!("prelude: {e}"));
            return Ok(());
        }
        let plugins = match plugin_setup(&*self.platform, &self.dir, texts.iter().map(|(n, _)| n.as_str()), &self.packages) {
            Ok(p) => p,
            Err(e) => {
                self.error = Some(e);
                return Ok(());
            }
        };
        for w in &plugins.warnings {
            crate::note!("warning: {w}");
        }
        // The game's own files naming a package's internal files.
        for w in self.export_warnings(&texts) {
            if self.config_warned.insert(w.clone()) {
                crate::note!("warning: {w}");
            }
        }
        self.plugins = plugins.names;
        if let Err(e) = self.load_wasm_plugins() {
            self.error = Some(e);
            return Ok(());
        }
        let pre = plugins.line;
        let (body, map) = join_sources(1 + pre.lines().count() as i64, &texts);
        let src = format!("!ys-0\n{pre}{body}{DRIVER}\n=>: nil\n");
        match self.ys.eval_owned(&src, &owners(&map), true) {
            Ok(_) => {
                self.error = None;
                self.good_stamp = self.stamp.clone();
                self.source_map = map;
                // The debugger's breakpoints follow the files to their new lines.
                if self.debug_state()["on"] == true {
                    self.debug(&json!({}));
                }
                {
                    let mut defs = HashMap::new();
                    let mut init_shape = None;
                    for (name, text) in &texts {
                        if let Ok(info) = file_defs(name, text) {
                            if info.init_shape.is_some() {
                                init_shape = info.init_shape.clone();
                            }
                            defs.insert(name.clone(), info);
                        }
                    }
                    let has_plugins = defs.keys().any(|f| f.starts_with("plugins/"));
                    let (warnings, clash) = if has_plugins { plugin_clashes(prelude_defs(), &defs) } else { (vec![], None) };
                    for w in warnings {
                        if self.config_warned.insert(w.clone()) {
                            crate::note!("warning: {w}");
                        }
                    }
                    if let Some(e) = clash {
                        self.error = Some(e);
                    }
                    self.file_defs = defs;
                    self.init_shape = init_shape;
                }
                self.refresh_config_and_shaders();
            }
            Err(e) => self.error = Some(self.place_error(&e.0, &map, &texts)),
        }
        Ok(())
    }

    /// Load the modules of the game's `kind: wasm` plugins (#489) into its
    /// runtime, before its code: a hot reload loads each one again in its
    /// old place, and drops the ones the game no longer has.
    pub(super) fn load_wasm_plugins(&mut self) -> std::result::Result<(), String> {
        let manifests = package_manifests(&*self.platform, &self.dir, &self.packages)?;
        let wasm = crate::plugin_manifest::wasm_plugins(&manifests);
        let ysc = self.ys.ysc();
        for (name, spec) in &wasm {
            let path = self.dir.join("plugins").join(name).join(&spec.module);
            let bytes = self.platform.read(&path).map_err(|e| format!("plugins/{name}/{}: {e}", spec.module))?;
            ysc.load_wasm(name, &bytes, &wasm_functions(spec)).map_err(|e| {
                let e = e.strip_prefix(&format!("{name}.wasm: ")).unwrap_or(&e);
                format!("plugins/{name}/{}: {e}", spec.module)
            })?;
        }
        ysc.keep_wasm(&wasm.into_iter().map(|(n, _)| n).collect::<Vec<_>>());
        Ok(())
    }

    pub(super) fn refresh_config_and_shaders(&mut self) {
        let cfg = self.ys.eval("!ys-0\n=>: (if (resolve (quote config)) (config) {})\n");
        match cfg {
            Ok(mut v) => {
                // A sandboxed game's config is the one it started with
                // (src/sandbox.rs).
                if crate::sandbox::current().is_some_and(|a| !a.all)
                    && let Some(first) = &self.first_config
                {
                    v = first.clone();
                }
                // Keys from before the groups: a game that never loaded doesn't
                // start, and a running one keeps the config it has.
                let moved = crate::config_keys::moved(&v);
                let old_names = moved.is_some();
                if let Some(e) = moved {
                    self.error = Some(format!("config(): {e}"));
                    v = self.raw_config.clone();
                }
                let mut warn = crate::config_keys::check(&v);
                match &self.first_config {
                    Some(first) => warn.extend(crate::config_keys::keep_start_only(first, &mut v)),
                    None if v.is_object() && !old_names => self.first_config = Some(v.clone()),
                    None => {}
                }
                // Every reader below takes the flat keys; the host and the
                // tools see config() as the game wrote it.
                let written = std::mem::replace(&mut v, Value::Null);
                v = crate::config_keys::flat(&written);
                self.config = Config::read(&v, &mut warn);
                // Sandboxed: http only to the hosts the launcher allowed too.
                if let Some(a) = crate::sandbox::current() {
                    self.config.http = a.http_hosts(&self.config.http);
                    // Never this machine or its network unless allowed: set
                    // here so a hosted game's own process (gay host
                    // --sandboxed) gets it too, not only `gay run`.
                    self.http.public_only = a.public_only();
                }
                apply_memory_limit(&v, &mut warn);
                self.config_rate = self.config.tick_rate;
                if let Some(r) = self.rate_override {
                    self.config.tick_rate = r;
                }
                match crate::version::check_engine(v.get("engine")) {
                    Ok(None) => {}
                    Ok(Some(warning)) => crate::note!("warning: {warning}"),
                    Err(e) => self.error = Some(format!("config(): {e}")),
                }
                for w in crate::plugin_manifest::config_warnings(&v, &self.plugins) {
                    crate::note!("warning: {w}");
                }
                let packs: Vec<String> = crate::packs::all(&*self.platform, &self.dir).into_iter().map(|(n, _)| n).collect();
                let (o, w) = crate::pack_override::Overrides::read(&v, &packs);
                warn.extend(w);
                // Files the packages moved (renamed: in their plugin.yaml).
                let manifests = package_manifests(&*self.platform, &self.dir, &self.packages).unwrap_or_default();
                let o = o.with_renames(&crate::plugin_manifest::renames(&manifests));
                crate::packs::set_overrides(&self.dir, o.clone());
                self.pack_overrides = o;
                // A game's own plugins/<name>/ stands in for the built-in
                // package of that name, so requires: may name it too.
                if self.error.is_none()
                    && let Err(e) = crate::capabilities::check_requires(
                        v.get("requires"),
                        &*self.platform,
                        &self.plugins,
                        &builtin_names(),
                        &gay_ys_host::plugins::names(),
                    )
                {
                    self.error = Some(format!("config(): {e}"));
                }
                // And what the plugins it loads require.
                let needs = crate::plugin_manifest::capabilities_of(&manifests, &self.plugins, crate::capabilities::ALL);
                if self.error.is_none()
                    && let Err(e) = crate::capabilities::check_plugin_needs(&needs, &*self.platform)
                {
                    self.error = Some(format!("config(): {e}"));
                }
                // Each warning once a game, not on every hot reload.
                for w in warn {
                    if self.config_warned.insert(w.clone()) {
                        crate::note!("warning: config: {w}");
                    }
                }
                self.sources.allowed = crate::plugin_sources::required(&v);
                if self.videos.backend.is_none() {
                    self.videos.backend = gay_ys_host::plugins::picture_backend(&self.sources.allowed);
                }
                // The game's own plugins/<name>/ of kind: source run as
                // programs (crates/gay-desktop/src/process_source.rs), before a compiled-in
                // plugin of the same name.
                #[cfg(not(target_arch = "wasm32"))]
                {
                    let procs = self.platform.process_sources(&self.dir, &self.plugins, &manifests);
                    // The folder a compiled-in source may work in: the
                    // game's, or in the editor the folder being edited.
                    let root = self.files.root.clone();
                    self.sources.backends = Box::new(move |name| procs(name).or_else(|| gay_ys_host::plugins::source_backend_in(name, &root)));
                    // Sources reach the system: none for a sandboxed game.
                    if crate::sandbox::current().is_some_and(|a| !a.all) {
                        self.sources.backends = Box::new(|_| None);
                        self.sources.off = Some("a sandboxed game runs no sources (they reach the system)".into());
                    }
                }
                self.raw_config = if written.is_object() { written } else { json!({}) };
            }
            Err(e) => self.error = Some(format!("config(): {e}")),
        }
        match self.ys.eval("!ys-0\n=>: deref(engine-shaders)\n") {
            Ok(v) => self.shaders = v,
            Err(e) => self.error = Some(format!("defshader: {e}")),
        }
        self.load_font_metrics();
        self.apply_lang();
        self.refresh_particles();
    }

    /// Hand particles/ (with the editor's overrides and live edits, and the
    /// frame clips in animations/ its sprites play) to the prelude's
    /// `particle-registry`, for the renderer, and print the warnings in
    /// particles/ and vfx/ (unknown keys, which they ignore). Only when they
    /// changed, and never for a game without particle or effect files.
    pub fn refresh_particles(&mut self) {
        let mut from = json!({"particles": self.env_scenes("particles"), "animations": self.env_scenes("animations"), "vfx": self.env_scenes("vfx")});
        for kind in PARTICLE_KINDS {
            if let (Some(edits), Some(files)) = (self.particle_edits.get(kind).and_then(Value::as_object), from[kind].as_object_mut()) {
                for (name, v) in edits {
                    if v.is_null() {
                        files.remove(name);
                    } else {
                        files.insert(name.clone(), v.clone());
                    }
                }
            }
        }
        if from == self.particles_from {
            return;
        }
        let empty = |k: &str| from[k].as_object().is_none_or(|m| m.is_empty());
        self.particles = if empty("particles") && empty("vfx") {
            json!({})
        } else {
            match self.ys.eval(&format!("!ys-0
engine-particles-in =:: {from}
=>: engine-particle-files(engine-particles-in)
")) {
                Ok(mut v) => {
                    print_vfx_warnings(&v["vfx-warnings"]);
                    let mut systems = v["systems"].take();
                    print_particle_warnings(&mut systems);
                    if systems.is_object() { systems } else { json!({}) }
                }
                Err(e) => {
                    // Every system draws as this error.
                    let why = json!({"error": format!("particle-registry: {}", e.0)});
                    let names = from["particles"].as_object().map(|m| m.keys().cloned().collect::<Vec<_>>()).unwrap_or_default();
                    Value::Object(names.into_iter().map(|k| (k, why.clone())).collect())
                }
            }
        };
        self.particles_from = from;
    }

    /// Note particles/, animations/ and vfx/ files that an input.scene-edit
    /// changes, so the renderer draws the edited systems and new warnings print.
    pub(super) fn note_particle_edit(&mut self, input: &Value) {
        let Some(edit) = input.get("scene-edit") else { return };
        let mut changed = false;
        for kind in PARTICLE_KINDS {
            if let Some(m) = edit.get(kind).and_then(Value::as_object).filter(|m| !m.is_empty()) {
                if !self.particle_edits[kind].is_object() {
                    self.particle_edits[kind] = json!({});
                }
                for (k, v) in m {
                    self.particle_edits[kind][k] = v.clone();
                }
                changed = true;
            }
        }
        if changed {
            self.refresh_particles();
        }
    }

    /// Hand lang/*.yaml, the wanted languages and config's default-locale
    /// to the prelude as engine-lang (76-lang.ys `lang-impl-load`), which
    /// picks the language `tr` uses. Runs after each load, when a file in
    /// lang/ changes and on a `locale` effect.
    pub(super) fn apply_lang(&mut self) {
        let arg = self.lang_arg();
        if arg["files"].as_object().is_some_and(|m| m.is_empty()) && !self.lang_set {
            // The prelude's own engine-lang is already the empty one.
            return;
        }
        self.lang_set = true;
        if let Err(e) = self.ys.eval(&format!("!ys-0
engine-lang-in =:: {arg}
engine-lang =: lang-impl-load(engine-lang-in)
=>: nil
")) {
            self.error = Some(format!("lang: {e}"));
        }
    }

    /// What `lang-impl-load` gets: `{"files": {locale: table}, "want":
    /// [code ..], "fallback": default-locale}` (also `dump`'s "lang").
    pub fn lang_arg(&self) -> Value {
        let want: Vec<String> = self.locale_choice.iter().cloned().chain(player_locales()).collect();
        let fallback = self.raw_config.get("default-locale").cloned().unwrap_or(Value::Null);
        json!({"files": self.scenes.lang(), "want": want, "fallback": fallback})
    }

    /// Take `locale` effects out of fx (`set-locale`): the last one wins,
    /// and null goes back to the system languages.
    pub(super) fn apply_locale(&mut self, fx: Vec<Value>) -> Vec<Value> {
        let (mine, rest): (Vec<Value>, Vec<Value>) = fx.into_iter().partition(is_locale_effect);
        if let Some(last) = mine.last() {
            let choice = last["locale"].as_str().filter(|s| !s.is_empty()).map(str::to_string);
            if choice != self.locale_choice {
                self.locale_choice = choice;
                self.apply_lang();
            }
        }
        rest
    }

    /// Name the file a load error is in. Most errors carry a line number in
    /// the joined source; some (an unclosed paren) don't. Then each file
    /// changed since the last good load is compiled alone, in load order,
    /// and the first that fails is the one. (A file that compiles is
    /// evaluated by that, which a successful reload would do anyway.)
    pub(super) fn place_error(&self, msg: &str, map: &SourceMap, texts: &[(String, String)]) -> String {
        let fixed = map.fix(msg);
        if texts.len() < 2 || map.has_position(msg) {
            return fixed;
        }
        let changed = |name: &str| {
            let path = self.dir.join(name);
            let now = self.stamp.iter().find(|(p, _)| *p == path);
            let then = self.good_stamp.iter().find(|(p, _)| *p == path);
            now.is_none() || now != then
        };
        for (name, text) in texts.iter().filter(|(n, _)| changed(n)) {
            let (body, one) = join_sources(1, std::slice::from_ref(&(name.clone(), text.clone())));
            if let Err(e) = self.ys.eval_owned(&format!("!ys-0\n{body}=>: nil\n"), &owners(&one), false) {
                let normalized = e.0.replace("ys-eval:", "ys:");
                let f = one.fix(&normalized);
                return if f.starts_with(&format!("{name}:")) {
                    f
                } else {
                    f.replacen("main.ys: ", &format!("{name}: "), 1)
                };
            }
        }
        fixed
    }

    /// Hand the metrics of the fonts in `assets/` to the prelude, for
    /// `text-width` and friends (`engine-fonts` in 75-text.ys). Each font's
    /// entry carries `"shaper"`, the id of the file registered for shaping.
    pub(super) fn load_font_metrics(&mut self) {
        let fonts = game_fonts(&*self.platform, &self.dir);
        let (mut metrics, problems) = crate::fonts::metrics_of(fonts, |p| self.platform.read(p));
        for p in problems {
            crate::note!("{p}");
        }
        // Each font's fallback fonts (config `fonts`), for text-width; a
        // problem is said once a game, not on every reload.
        for p in crate::fonts::add_fallbacks(&mut metrics, &self.config.font_fallbacks) {
            if self.config_warned.insert(p.clone()) {
                crate::note!("warning: config: {p}");
            }
        }
        if metrics.as_object().is_some_and(|m| !m.is_empty())
            && let Err(e) = self.ys.eval(&format!("!ys-0\nengine-fonts =:: {metrics}\nreset!: rich-impl-cache {{}}\n=>: nil\n")) {
            self.error = Some(format!("font metrics: {e}"));
        }
    }
}
