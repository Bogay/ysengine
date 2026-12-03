//! `gay-engine vfx-strip <game-dir> <system> --out FILE.png`: a contact sheet
//! of a particle system, drawn at several ages side by side into one PNG,
//! with no window. Reviews and agents read an effect from it the way they
//! read a `shot`.
//!
//!   --times 0,0.1,0.5,1   the ages (seconds) to draw, one cell each
//!   --seed N              the instance's seed (1)
//!   --cell WxH            each cell's size (160x160)
//!   --cols N              cells a row (4, or fewer times)
//!   --origin X,Y          where the emitter is in a cell (its middle)
//!   --with JSON           params, as `{particles ..., with}` takes them
//!   --burst N             a burst of N at the start, for a system without spawn blocks
//!   --vfx-quality Q       the share drawn (1)
//!
//! Each cell says its age and how many particles are alive (at quality 1).

use crate::game::Game;
use crate::gpu;
use crate::save::Saves;
use anyhow::{Context, Result, bail};
use serde_json::{Map, Value, json};
use std::path::Path;

#[derive(Clone, Debug, Default)]
pub struct Opts {
    pub times: Option<Vec<f64>>,
    pub cell: Option<(u32, u32)>,
    pub cols: Option<u32>,
    pub origin: Option<(f64, f64)>,
    pub with: Option<Map<String, Value>>,
    pub burst: Option<u64>,
}

pub const DEFAULT_TIMES: [f64; 8] = [0.0, 0.1, 0.25, 0.5, 0.75, 1.0, 1.5, 2.0];

/// Parse `WxH`.
pub fn parse_cell(s: &str) -> Result<(u32, u32)> {
    let (w, h) = s
        .split_once(['x', 'X'])
        .context("--cell needs WxH, such as 160x160")?;
    let (w, h): (u32, u32) = (w.trim().parse()?, h.trim().parse()?);
    anyhow::ensure!(
        (8..=2048).contains(&w) && (8..=2048).contains(&h),
        "--cell: each side from 8 to 2048 pixels"
    );
    Ok((w, h))
}

/// The view of the sheet and its size: one clipped cell per age.
pub fn sheet(name: &str, counts: &[usize], o: &Opts, seed: u64) -> (Vec<Value>, (u32, u32)) {
    let times = o.times.clone().unwrap_or_else(|| DEFAULT_TIMES.to_vec());
    let (w, h) = o.cell.unwrap_or((160, 160));
    let cols = o.cols.unwrap_or(4).clamp(1, times.len().max(1) as u32);
    let rows = (times.len() as u32).div_ceil(cols).max(1);
    let (ox, oy) = o.origin.unwrap_or((w as f64 / 2.0, h as f64 / 2.0));
    let mut view = Vec::new();
    for (i, t) in times.iter().enumerate() {
        let (x0, y0) = (
            ((i as u32) % cols * w) as f64,
            ((i as u32) / cols * h) as f64,
        );
        let mut p = json!({"particles": name, "t": t, "seed": seed, "x": x0 + ox, "y": y0 + oy});
        if let Some(wth) = &o.with {
            p["with"] = Value::Object(wth.clone());
        }
        if let Some(b) = o.burst {
            p["burst"] = json!(b);
        }
        let n = counts.get(i).copied().unwrap_or(0);
        view.push(json!({"group": [
            p,
            {"text": format!("t {t}s  {n}"), "x": x0 + 4.0, "y": y0 + 4.0, "size": 1, "color": "#8a91a3"},
            {"rect": [x0, y0, w, h], "fill": false, "line": 1, "color": "#2a3042"}
        ], "clip": [x0, y0, w, h]}));
    }
    (view, (cols * w, rows * h))
}

pub fn run(
    dir: &Path,
    name: &str,
    out: &Path,
    o: &Opts,
    seed: Option<u64>,
    quality: Option<f64>,
) -> Result<()> {
    let game = Game::open(dir, 1, Saves::default())?;
    if let Some(e) = &game.error {
        bail!("{e}");
    }
    let mut lib = gay_particles::Library::new();
    lib.set(&game.particles);
    if !lib.has(name) {
        bail!(
            "no particle system {name:?} in {}/particles (it has {:?})",
            dir.display(),
            lib.names()
        );
    }
    let seed = seed.unwrap_or(1);
    // How many are alive in each cell, at full quality.
    let (view, size) = sheet(name, &[], o, seed);
    let mut counts = Vec::new();
    for cell in &view {
        let p = &cell["group"][0];
        // Its own particles and those of its on-death events.
        let live = lib.live(p, 1.0).map_err(anyhow::Error::msg)?;
        counts.push(live.iter().map(|(_, ps)| ps.len()).sum());
    }
    let (view, _) = sheet(name, &counts, o, seed);
    let instance = gpu::instance();
    let (mut gpu, _) = pollster::block_on(gpu::Gpu::new(
        &instance,
        None,
        None,
        crate::packs::GameAssets::of(dir),
    ))?;
    gpu.set_particles(&game.particles);
    gpu.vfx_quality = quality.unwrap_or(1.0);
    gpu.linear = game.config.linear;
    let img = gpu.render_to_image(size, game.config.background, view.iter(), None)?;
    if let Some(d) = out.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(d).with_context(|| format!("making {}", d.display()))?;
    }
    img.save(out)?;
    println!(
        "saved {} ({} ages of {name}, {}x{})",
        out.display(),
        counts.len(),
        size.0,
        size.1
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sheet_has_a_cell_per_age() {
        let o = Opts {
            times: Some(vec![0.0, 0.5, 1.0, 2.0, 3.0]),
            cell: Some((100, 80)),
            cols: Some(2),
            ..Default::default()
        };
        let (view, size) = sheet("fire", &[1, 2, 3, 4, 5], &o, 7);
        assert_eq!(view.len(), 5);
        assert_eq!(size, (200, 240));
        let last = &view[4]["group"];
        assert_eq!(last[0]["t"], 3.0);
        assert_eq!(last[0]["x"], 50.0);
        assert_eq!(last[0]["y"], 200.0);
        assert_eq!(last[1]["text"], "t 3s  5");
        assert_eq!(view[4]["clip"], json!([0.0, 160.0, 100, 80]));
        assert_eq!(parse_cell("64x32").unwrap(), (64, 32));
        assert!(parse_cell("64").is_err());
    }
}
