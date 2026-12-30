//! `gay edit <dir> --cmd CMDS`: the scene editor without a window,
//! driven by commands (for agents and scripts).
//!
//! The editor game runs as under `gay edit`, with its game hosted
//! beside it, but nothing is shown. Each command goes to the editor's
//! update as `input.cmd`, and the editor answers it with a `cmd-reply`
//! effect (editor/src/90-cmd.ys) through the same functions its panels
//! use. Each reply is printed as one JSON line on stdout.
//!
//! CMDS is YAML (so JSON too): one command map, or a list of them, run in
//! order and stopping at the first that fails (the exit code is then 1).
//! `--cmd -` reads one command per line from stdin instead, answers each
//! as it comes, and goes on after a failure.
//!
//! `shot` is the engine's own: it renders the editor's window to a PNG
//! (`{cmd: shot, out: FILE.png, size: [w, h]}`), once the hosted game has
//! caught up.

use gay_core::game::Game;
use gay_core::save::Saves;
use gay_render::gpu;
use gay_render::host_input::fill_input;
use crate::{host, host_after, host_before};
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// How many updates a command may take to be answered (each answers the
/// editor's file requests of the one before).
const MAX_UPDATES: usize = 200;
/// How long a shot waits for the hosted game to catch up.
const HOST_WAIT: Duration = Duration::from_secs(60);
/// How long a command waits for a source's answer (a Blender export may
/// take minutes: crates/gay-blender's TIMEOUT_SECS, and some).
const SOURCE_WAIT: Duration = Duration::from_secs(330);

struct Runner {
    game: Game,
    hosts: host::Hosts,
    instance: wgpu::Instance,
    gpu: Option<gpu::Gpu>,
    assets: PathBuf,
    size: (u32, u32),
    /// The editor's `mesh-make` and `mesh-free` effects from before a `shot`
    /// opened the renderer, which gets them when it opens.
    meshes: Vec<Value>,
}

impl Runner {
    /// One update of the editor with input (filled in like a live run's).
    fn step(&mut self, mut input: Value) -> Vec<Value> {
        fill_input(&mut input, 0.0, self.game.tick);
        input["screen"] = json!({"width": self.size.0, "height": self.size.1});
        let places = host_before(&mut self.hosts, &mut self.game, self.gpu.as_mut(), &mut input);
        crate::answer_all(&mut self.game, self.gpu.as_mut(), self.size, &mut input, &mut self.hosts);
        let written = std::mem::take(&mut self.game.assets_written);
        let written = if written.is_empty() { written } else { crate::app::effects::written_assets(&self.hosts, &self.game.files.root, &written) };
        if let Some(g) = self.gpu.as_mut().filter(|_| !written.is_empty()) {
            g.invalidate_assets(&written);
        }
        let fx = self.game.update(&input);
        host_after(&mut self.hosts, &self.game, self.gpu.as_mut(), &input, &fx, &places);
        for e in &fx {
            if ["mesh-make", "mesh-free", "image-make"].iter().any(|k| e.get(k).is_some()) {
                match self.gpu.as_mut() {
                    Some(g) => g.made_effect(e),
                    None => self.meshes.push(e.clone()),
                }
            } else if let Some(m) = e.get("log") {
                // stdout is for the replies.
                eprintln!("[log] {}", m.as_str().map(str::to_string).unwrap_or_else(|| m.to_string()));
            }
        }
        fx
    }

    fn error(&self) -> Result<()> {
        match &self.game.error {
            Some(e) => bail!("the editor stopped: {e}"),
            None => Ok(()),
        }
    }

    /// Update until the editor's file requests are all answered.
    fn settle(&mut self) -> Result<()> {
        for _ in 0..MAX_UPDATES {
            self.error()?;
            if !self.game.has_fs_requests() {
                return Ok(());
            }
            self.step(json!({}));
        }
        bail!("the editor kept asking for files")
    }

    /// Run one command and return its reply.
    fn run(&mut self, cmd: &Value) -> Result<Value> {
        if cmd.get("cmd").and_then(Value::as_str) == Some("shot") {
            return Ok(self.shot(cmd));
        }
        let mut input = json!({"cmd": cmd});
        let started = Instant::now();
        let mut updates = 0;
        while updates < MAX_UPDATES {
            // A command waiting for the hosted game (debug, profile): its
            // answer comes from another process, so wait for it rather
            // than spend the updates.
            if updates > 0 && self.hosts.any_busy() && started.elapsed() < HOST_WAIT {
                std::thread::sleep(Duration::from_millis(2));
                continue;
            }
            if updates > 0 && self.game.sources.calls_out() && started.elapsed() < SOURCE_WAIT {
                std::thread::sleep(Duration::from_millis(5));
                continue;
            }
            updates += 1;
            let fx = self.step(input);
            self.error()?;
            if let Some(r) = fx.iter().find_map(|e| e.get("cmd-reply")) {
                let r = r.clone();
                self.settle()?;
                return Ok(r);
            }
            input = json!({});
        }
        bail!("the editor did not answer {cmd}")
    }

    /// Render the editor's window to a PNG.
    fn shot(&mut self, cmd: &Value) -> Value {
        let mut reply = json!({"cmd": "shot"});
        if let Some(t) = cmd.get("tag") {
            reply["tag"] = t.clone();
        }
        match self.try_shot(cmd) {
            Ok(path) => {
                reply["ok"] = json!(true);
                reply["path"] = json!(path);
            }
            Err(e) => {
                reply["ok"] = json!(false);
                reply["error"] = json!(format!("{e:#}"));
            }
        }
        reply
    }

    fn try_shot(&mut self, cmd: &Value) -> Result<String> {
        let out = cmd.get("out").and_then(Value::as_str).context("shot needs out: FILE.png")?.to_string();
        if let Some([w, h]) = cmd.get("size").and_then(Value::as_array).map(Vec::as_slice) {
            let w = w.as_u64().context("size: [w, h]")? as u32;
            let h = h.as_u64().context("size: [w, h]")? as u32;
            anyhow::ensure!((64..=8192).contains(&w) && (64..=8192).contains(&h), "size: [w, h] from 64 to 8192");
            self.size = (w, h);
        }
        if self.gpu.is_none() {
            let (g, _) = pollster::block_on(gpu::Gpu::new(&self.instance, None, None, gay_core::packs::GameAssets(self.assets.clone())))?;
            let g = self.gpu.insert(g);
            for e in std::mem::take(&mut self.meshes) {
                g.made_effect(&e);
            }
        }
        // The hosted game shows the scene as it is now: let it finish what
        // the edits asked, then update the editor once so its view sees it.
        for _ in 0..3 {
            self.wait_hosts();
            self.step(json!({}));
            self.settle()?;
        }
        self.wait_hosts();
        let gpu = self.gpu.as_mut().expect("opened above");
        if self.hosts.used {
            self.hosts.sync(gpu);
        }
        for p in gpu.set_shaders(&self.hosts.shaders(&self.game.shaders)) {
            eprintln!("{p}");
        }
        gpu.set_particles(&self.hosts.particles(&self.game.particles));
        gpu.time = self.game.time();
        gpu.tick = self.game.tick;
        gpu.linear = self.game.config.linear;
        if let Some(p) = gpu.set_hdr(self.game.config.hdr) {
            eprintln!("{p}");
        }
        gpu.set_font_fallbacks(&self.game.config.font_fallbacks);
        let img = gpu.render_to_image(self.size, self.game.config.background, self.game.view.nodes(), self.game.error.as_deref())?;
        if let Some(dir) = std::path::Path::new(&out).parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir).with_context(|| format!("making {}", dir.display()))?;
        }
        img.save(&out).with_context(|| format!("writing {out}"))?;
        Ok(out)
    }

    /// Wait (a while) until no hosted game is busy.
    fn wait_hosts(&mut self) {
        let start = Instant::now();
        while start.elapsed() < HOST_WAIT {
            // Not status(): that would take a host-state answer the
            // editor has yet to see.
            if !self.hosts.any_busy() {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        eprintln!("[cmd] the hosted game is still busy after {}s", HOST_WAIT.as_secs());
    }
}

/// The commands in CMDS: one map, or a list of them.
fn parse_commands(text: &str) -> Result<Vec<Value>> {
    match gay_core::scenes::parse_yaml(text).context("--cmd: not YAML")? {
        Value::Array(a) => Ok(a),
        v @ Value::Object(_) => Ok(vec![v]),
        other => bail!("--cmd: a command map or a list of them, not {other}"),
    }
}

pub fn run(mut args: crate::Args, cmds: String, root: PathBuf) -> Result<()> {
    let batch = if cmds == "-" { None } else { Some(parse_commands(&cmds)?) };
    let seed = args.seed.unwrap_or(1);
    args.dir = crate::editor_dir(&args)?;
    let mut game = Game::open_edit(Box::new(gay_desktop::os::Desktop::HEADLESS.with_hooks(crate::runtime_packs::http_hooks())), &crate::editor_fs::EDITOR_CMD, &args.dir, &root, seed, Saves::default())?;
    // Sources answer here as in the window (the Blender import runs Blender).
    game.sources.mode = gay_core::plugin_sources::Mode::Live;
    if let Some(e) = &game.error {
        bail!("the editor does not load: {e}");
    }
    let mut hosts = host::Hosts::new(seed);
    hosts.mute = true;
    hosts.root = game.files.root.clone();
    let size = (game.config.width, game.config.height);
    let mut r = Runner { game, hosts, instance: gpu::instance(), gpu: None, assets: args.dir.join("assets"), size, meshes: Vec::new() };
    // The editor lists the folder and opens the first scene.
    r.step(json!({}));
    r.settle()?;
    let mut out = std::io::stdout().lock();
    let mut failed = false;
    let mut answer = |r: &mut Runner, c: &Value| -> Result<bool> {
        let reply = r.run(c)?;
        writeln!(out, "{reply}")?;
        out.flush()?;
        Ok(reply.get("ok") == Some(&json!(true)))
    };
    match batch {
        Some(list) => {
            for c in &list {
                if !answer(&mut r, c)? {
                    failed = true;
                    break;
                }
            }
        }
        None => {
            for line in std::io::stdin().lock().lines() {
                let line = line?;
                if line.trim().is_empty() {
                    continue;
                }
                match gay_core::scenes::parse_yaml(&line) {
                    Ok(c) => failed |= !answer(&mut r, &c)?,
                    Err(e) => {
                        failed = true;
                        writeln!(std::io::stdout(), "{}", json!({"ok": false, "error": format!("not a command: {e}")}))?;
                    }
                }
            }
        }
    }
    let last = r.run(&json!({"cmd": "scenes"}))?;
    if last.get("dirty") == Some(&json!(true)) {
        eprintln!("[cmd] the scene has unsaved changes (add {{cmd: save}} to keep them)");
    }
    let clips: Vec<&str> = last
        .get("unsaved")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).filter(|p| p.starts_with("animations/")).collect())
        .unwrap_or_default();
    if !clips.is_empty() {
        eprintln!(
            "[cmd] unsaved clips: {} (add {{cmd: anim-save, clip: NAME}} for a timeline clip, or {{cmd: frame-clip, clip: NAME, save: true}} for a frame clip, to keep them)",
            clips.join(", ")
        );
    }
    let tilesets: Vec<&str> = last
        .get("unsaved")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).filter(|p| p.starts_with("tilesets/")).collect())
        .unwrap_or_default();
    if !tilesets.is_empty() {
        eprintln!("[cmd] unsaved tilesets: {} (add {{cmd: tileset-save, tileset: NAME}} to keep them)", tilesets.join(", "));
    }
    if failed {
        std::process::exit(1);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_are_a_map_or_a_list() {
        assert_eq!(parse_commands("{cmd: save}").unwrap(), vec![json!({"cmd": "save"})]);
        let two = parse_commands(r#"[{"cmd": "add", "entity": {"id": "a"}}, {cmd: undo}]"#).unwrap();
        assert_eq!(two, vec![json!({"cmd": "add", "entity": {"id": "a"}}), json!({"cmd": "undo"})]);
        assert!(parse_commands("save").is_err());
        assert!(parse_commands("[").is_err());
    }
}
